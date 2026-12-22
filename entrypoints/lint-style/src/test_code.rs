use std::path::{Path, PathBuf};

use proc_macro2::{TokenStream, TokenTree};
use syn::{Attribute, Item, Meta};

/// Reads the `cfg` predicates that depend on a test build.
pub struct TestCfg;

impl TestCfg {
    /// Whether the attributes compile their target only in a test build.
    pub fn is_test_only(attrs: &[Attribute]) -> bool {
        attrs.iter().any(|attr| {
            Self::is_test_function(attr)
                || attr.path().is_ident("cfg")
                    && match &attr.meta {
                        Meta::List(list) => Self::requires_test(list.tokens.clone()),
                        _ => false,
                    }
        })
    }

    /// Whether the attribute makes its target depend on a test build in any way, including `not(test)` and test features.
    pub fn depends_on_test(attr: &Attribute) -> bool {
        let (Some(name), Meta::List(list)) = (attr.path().get_ident(), &attr.meta) else {
            return false;
        };
        Self::predicate_mentions_test(&name.to_string(), list.tokens.clone())
    }

    /// Whether `name(tokens)` is a `cfg` or a `cfg_attr` whose predicate depends on a test build.
    pub fn predicate_mentions_test(name: &str, tokens: TokenStream) -> bool {
        match name {
            "cfg" => Self::mentions_test(tokens),
            // Only the predicate counts, not the attributes that follow the first comma.
            "cfg_attr" => Self::mentions_test(tokens.into_iter().take_while(|token| !Self::is_punct(token, ',')).collect()),
            _ => false,
        }
    }

    pub fn is_test_function(attr: &Attribute) -> bool {
        attr.path().segments.last().is_some_and(|segment| segment.ident == "test")
    }

    fn mentions_test(tokens: TokenStream) -> bool {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        tokens.iter().enumerate().any(|(index, token)| match token {
            TokenTree::Ident(ident) if ident == "test" => !tokens.get(index + 1).is_some_and(|next| Self::is_punct(next, '=')),
            TokenTree::Ident(ident) if ident == "feature" => tokens.get(index + 2).is_some_and(Self::is_test_feature),
            TokenTree::Group(group) => Self::mentions_test(group.stream()),
            _ => false,
        })
    }

    fn requires_test(tokens: TokenStream) -> bool {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        match tokens.as_slice() {
            [TokenTree::Ident(ident)] => ident == "test",
            [TokenTree::Ident(ident), TokenTree::Group(group)] if ident == "all" => {
                let members: Vec<TokenTree> = group.stream().into_iter().collect();
                members
                    .split(|token| Self::is_punct(token, ','))
                    .any(|member| Self::requires_test(member.iter().cloned().collect()))
            }
            _ => false,
        }
    }

    fn is_test_feature(token: &TokenTree) -> bool {
        let TokenTree::Literal(literal) = token else {
            return false;
        };
        literal.to_string().trim_matches('"').split(['-', '_']).any(|word| word.starts_with("test"))
    }

    fn is_punct(token: &TokenTree, expected: char) -> bool {
        matches!(token, TokenTree::Punct(punct) if punct.as_char() == expected)
    }
}

/// The files that hold only test code: those declared by a test-only `mod name;` and the integration tests of a crate.
#[derive(Default)]
pub struct TestPaths {
    modules: Vec<PathBuf>,
}

impl TestPaths {
    /// Records the test-only modules that the file at `path` declares.
    pub fn collect(&mut self, path: &Path, file: &syn::File) {
        let dir = match path.file_stem().and_then(|stem| stem.to_str()) {
            Some("lib" | "main" | "mod") | None => path.with_file_name(""),
            Some(_) => path.with_extension(""),
        };
        self.collect_items(&dir, &file.items, false);
    }

    fn collect_items(&mut self, dir: &Path, items: &[Item], in_test_module: bool) {
        for item in items {
            let Item::Mod(module) = item else {
                continue;
            };
            let path = dir.join(module.ident.to_string());
            let is_test = in_test_module || TestCfg::is_test_only(&module.attrs);
            match &module.content {
                Some((_, items)) => self.collect_items(&path, items, is_test),
                None if is_test => self.modules.push(path),
                None => {}
            }
        }
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.modules.iter().any(|module| path.starts_with(module) || path == module.with_extension("rs"))
            || path
                .ancestors()
                .any(|dir| dir.file_name().is_some_and(|name| name == "tests") && dir.with_file_name("Cargo.toml").is_file())
    }
}
