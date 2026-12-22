use std::collections::BTreeSet;

use proc_macro2::{TokenStream, TokenTree};
use syn::{
    Attribute, Item, ItemImpl, Macro, Type,
    spanned::Spanned as _,
    visit::{self, Visit},
};

use crate::test_code::TestCfg;

/// Traits that a guard or a value type implements. Implementing one does not make a type a fake of a production boundary.
const GENERAL_TRAITS: [&str; 14] = [
    "AsRef",
    "Clone",
    "Debug",
    "Default",
    "Deref",
    "DerefMut",
    "Display",
    "Drop",
    "Eq",
    "From",
    "Hash",
    "Iterator",
    "PartialEq",
    "TryFrom",
];

/// Finds the code that a test build adds to or removes from production code.
///
/// Test modules, test functions, imports, and fakes that implement a production trait are not hooks.
pub struct TestHookFinder {
    fakes: BTreeSet<String>,
    lines: BTreeSet<usize>,
}

impl TestHookFinder {
    /// Returns the line of the `cfg` of every hook, in order.
    pub fn find(file: &syn::File) -> BTreeSet<usize> {
        let mut finder = Self {
            fakes: BTreeSet::new(),
            lines: BTreeSet::new(),
        };
        finder.collect_fakes(&file.items);
        finder.visit_file(file);
        finder.lines
    }

    fn collect_fakes(&mut self, items: &[Item]) {
        let mut test_types = BTreeSet::new();
        let mut implementors = BTreeSet::new();
        for item in items {
            match item {
                Item::Struct(item) if TestCfg::is_test_only(&item.attrs) => {
                    test_types.insert(item.ident.to_string());
                }
                Item::Enum(item) if TestCfg::is_test_only(&item.attrs) => {
                    test_types.insert(item.ident.to_string());
                }
                Item::Impl(item) if TestCfg::is_test_only(&item.attrs) && Self::implements_boundary(item) => {
                    implementors.extend(Self::self_type(item));
                }
                Item::Mod(module) => {
                    if let Some((_, items)) = &module.content {
                        self.collect_fakes(items);
                    }
                }
                _ => {}
            }
        }
        self.fakes.extend(test_types.intersection(&implementors).cloned());
    }

    fn implements_boundary(item: &ItemImpl) -> bool {
        item.trait_
            .as_ref()
            .and_then(|(path, _)| path.segments.last())
            .is_some_and(|segment| !GENERAL_TRAITS.iter().any(|general| segment.ident == general))
    }

    fn self_type(item: &ItemImpl) -> Option<String> {
        match item.self_ty.as_ref() {
            Type::Path(path) => path.path.segments.last().map(|segment| segment.ident.to_string()),
            _ => None,
        }
    }

    fn is_allowed(&self, item: &Item) -> bool {
        match item {
            Item::Fn(item) => item.attrs.iter().any(TestCfg::is_test_function),
            Item::Mod(item) => TestCfg::is_test_only(&item.attrs),
            Item::Use(item) => TestCfg::is_test_only(&item.attrs),
            Item::Struct(item) => TestCfg::is_test_only(&item.attrs) && self.fakes.contains(&item.ident.to_string()),
            Item::Enum(item) => TestCfg::is_test_only(&item.attrs) && self.fakes.contains(&item.ident.to_string()),
            Item::Impl(item) => TestCfg::is_test_only(&item.attrs) && Self::self_type(item).is_some_and(|name| self.fakes.contains(&name)),
            _ => false,
        }
    }

    /// Looks for `#[cfg(test)]`, `#[cfg_attr(test, ..)]`, and `cfg!(test)` inside the tokens of a macro, which are not part of the syntax tree.
    fn scan_tokens(&mut self, tokens: TokenStream) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        for (index, token) in tokens.iter().enumerate() {
            let TokenTree::Group(group) = token else {
                continue;
            };
            let name = match index.checked_sub(1).map(|previous| &tokens[previous]) {
                Some(TokenTree::Punct(punct)) if punct.as_char() == '!' => index.checked_sub(2).map(|name| &tokens[name]),
                previous => previous,
            };
            if matches!(name, Some(TokenTree::Ident(ident)) if TestCfg::predicate_mentions_test(&ident.to_string(), group.stream())) {
                self.lines.insert(token.span().start().line);
            } else {
                self.scan_tokens(group.stream());
            }
        }
    }
}

impl<'ast> Visit<'ast> for TestHookFinder {
    fn visit_item(&mut self, item: &'ast Item) {
        if !self.is_allowed(item) {
            visit::visit_item(self, item);
        }
    }

    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        if TestCfg::depends_on_test(attr) {
            self.lines.insert(attr.span().start().line);
        }
    }

    fn visit_macro(&mut self, item: &'ast Macro) {
        let name = item.path.segments.last().map(|segment| segment.ident.to_string()).unwrap_or_default();
        if TestCfg::predicate_mentions_test(&name, item.tokens.clone()) {
            self.lines.insert(item.span().start().line);
        } else {
            self.scan_tokens(item.tokens.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::TestHookFinder;

    fn lines(text: &str) -> Vec<usize> {
        let file = syn::parse_file(text).expect("test source must parse");
        TestHookFinder::find(&file).into_iter().collect()
    }

    #[test]
    fn finds_test_only_code_wherever_an_attribute_can_stand() {
        for (name, text) in [
            ("field", "struct A {\n#[cfg(test)]\nb: u8 }"),
            ("method", "impl A {\n#[cfg(test)]\nfn b() {} }"),
            ("statement", "fn a() {\n#[cfg(test)]\nb(); }"),
            ("block", "fn a() {\n#[cfg(test)]\n{ b(); } }"),
            ("field value", "fn a() { A {\n#[cfg(test)]\nb: 1 }; }"),
            ("variant", "enum A {\n#[cfg(test)]\nB }"),
            ("match arm", "fn a() { match b {\n#[cfg(test)]\nC => {} _ => {} } }"),
            ("constant", "\n#[cfg(test)]\nconst A: u8 = 1;"),
            ("macro call", "fn a() {\nlet b = cfg!(test); }"),
            ("macro call by path", "fn a() {\nlet b = std::cfg!(test); }"),
            ("cfg_attr in macro tokens", "pin_project! {\n#[cfg_attr(test, derive(Debug))]\nstruct A {} }"),
            ("macro tokens", "fn a() { select! {\n#[cfg(test)]\n_ = b => {} } }"),
            ("cfg! in macro tokens", "fn a() { assert!(\ncfg!(test)); }"),
        ] {
            assert_eq!(lines(text), [2], "{name}");
        }
    }

    #[test]
    fn finds_every_predicate_that_depends_on_a_test_build() {
        for predicate in [
            "not(test)",
            "any(unix, test)",
            "all(test, unix)",
            r#"feature = "test-support""#,
            r#"feature = "testkit""#,
            r#"any(test, feature = "test-support")"#,
        ] {
            assert_eq!(lines(&format!("#[cfg({predicate})]\nfn a() {{}}")), [1], "{predicate}");
        }
        assert_eq!(lines("#[cfg_attr(not(test), allow(dead_code))]\nfn a() {}"), [1]);
    }

    #[test]
    fn ignores_predicates_that_do_not_depend_on_a_test_build() {
        for attr in ["cfg(unix)", r#"cfg(feature = "latest")"#, r#"cfg(target_os = "test")"#, "cfg_attr(unix, test)"] {
            assert_eq!(lines(&format!("#[{attr}]\nstruct A;")), [0; 0], "{attr}");
        }
    }

    #[test]
    fn allows_test_modules_test_functions_and_imports() {
        let text = r#"
#[cfg(test)]
use a::B;
#[cfg(test)]
mod declared;
#[cfg(all(test, unix))]
mod tests { #[cfg(test)] const A: u8 = 1; }
#[tokio::test]
#[cfg_attr(not(feature = "stable-test"), ignore)]
async fn runs() {}
"#;
        assert_eq!(lines(text), [0; 0]);
    }

    #[test]
    fn rejects_a_module_that_a_feature_can_add_to_a_production_build() {
        assert_eq!(lines("#[cfg(any(test, feature = \"test-support\"))]\nmod support {}"), [1]);
    }

    #[test]
    fn allows_a_fake_only_when_it_implements_a_production_trait() {
        let fake = "#[cfg(test)]\nstruct Fake;\n#[cfg(test)]\nimpl Fake {}\n#[cfg(test)]\nimpl Finder for Fake {}";
        assert_eq!(lines(fake), [0; 0]);

        let guard = "#[cfg(test)]\nstruct Guard;\n#[cfg(test)]\nimpl Drop for Guard { fn drop(&mut self) {} }";
        assert_eq!(lines(guard), [1, 3]);

        let production_type = "struct Store;\n#[cfg(test)]\nimpl Finder for Store {}";
        assert_eq!(lines(production_type), [2]);
    }
}
