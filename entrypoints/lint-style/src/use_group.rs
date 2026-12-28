use std::{cmp::Ordering, collections::BTreeSet};

use proc_macro2::Ident;
use syn::{Item, ItemUse, UseTree, ext::IdentExt as _, spanned::Spanned as _};

use crate::{report::CheckReport, source_file::SourceFile, workspace_crates::WorkspaceCrates};

/// Declaration order is the required order of import groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum UseGroup {
    Std,
    ThirdParty,
    Workspace,
    Crate,
    SelfModule,
    Super,
}

impl UseGroup {
    fn label(self) -> &'static str {
        match self {
            Self::Std => "std",
            Self::ThirdParty => "third-party",
            Self::Workspace => "workspace",
            Self::Crate => "crate",
            Self::SelfModule => "self",
            Self::Super => "super",
        }
    }

    fn boundary_error(self, previous: Self, blank_lines: usize) -> Option<String> {
        match (self.cmp(&previous), blank_lines) {
            (Ordering::Equal, 0) | (Ordering::Greater, 1) => None,
            (Ordering::Less, _) => Some(format!("use group `{}` must come before `{}`", self.label(), previous.label())),
            (Ordering::Equal, _) => Some(format!("blank line within `{}` use group", self.label())),
            (Ordering::Greater, 0) => Some(format!("missing blank line between `{}` and `{}` use groups", previous.label(), self.label())),
            (Ordering::Greater, found) => Some(format!(
                "expected one blank line between `{}` and `{}` use groups, found {found}",
                previous.label(),
                self.label()
            )),
        }
    }
}

pub struct UseGroupChecker<'a> {
    workspace_crates: &'a WorkspaceCrates,
}

impl<'a> UseGroupChecker<'a> {
    pub fn new(workspace_crates: &'a WorkspaceCrates) -> Self {
        Self { workspace_crates }
    }

    pub fn check(&self, source: &SourceFile, report: &mut CheckReport) {
        self.check_items(source, &source.ast().items, report);
    }

    fn check_items(&self, source: &SourceFile, items: &[Item], report: &mut CheckReport) {
        let local_modules: BTreeSet<String> = items
            .iter()
            .filter_map(|item| match item {
                Item::Mod(module) => Some(module.ident.unraw().to_string()),
                _ => None,
            })
            .collect();

        let mut previous: Option<(UseGroup, usize)> = None;
        for item in items {
            match item {
                Item::Use(item_use) => {
                    let line = item_use.use_token.span().start().line;
                    let group = match self.classify_use(item_use, &local_modules) {
                        Ok(Some(group)) => group,
                        Ok(None) => {
                            // An item without a root path has no place in the order.
                            previous = None;
                            continue;
                        }
                        Err(message) => {
                            report.errors.push(source.error(line, message));
                            // Avoid chaining boundary errors after an unusable item.
                            previous = None;
                            continue;
                        }
                    };

                    if let Some((previous_group, previous_end_line)) = previous {
                        let blank_lines = source.blank_lines_between(previous_end_line, line);
                        if let Some(message) = group.boundary_error(previous_group, blank_lines) {
                            report.errors.push(source.error(line, message));
                        }
                    }

                    previous = Some((group, item_use.semi_token.span().start().line));
                }
                Item::Mod(module) => {
                    previous = None;
                    if let Some((_, nested_items)) = &module.content {
                        self.check_items(source, nested_items, report);
                    }
                }
                _ => previous = None,
            }
        }
    }

    fn classify_use(&self, item: &ItemUse, local_modules: &BTreeSet<String>) -> Result<Option<UseGroup>, String> {
        let mut idents = Vec::new();
        Self::collect_root_idents(&item.tree, &mut idents);
        let local_modules = (item.leading_colon.is_none()).then_some(local_modules);
        let mut groups = idents.into_iter().map(|ident| self.classify_ident(ident, local_modules));
        let Some(first) = groups.next() else {
            return Ok(None);
        };
        if let Some(other) = groups.find(|group| *group != first) {
            return Err(format!("use item mixes `{}` and `{}` groups", first.label(), other.label()));
        }
        Ok(Some(first))
    }

    fn collect_root_idents<'tree>(tree: &'tree UseTree, idents: &mut Vec<&'tree Ident>) {
        match tree {
            UseTree::Path(path) => idents.push(&path.ident),
            UseTree::Name(name) => idents.push(&name.ident),
            UseTree::Rename(rename) => idents.push(&rename.ident),
            UseTree::Glob(_) => {}
            UseTree::Group(group) => {
                for item in &group.items {
                    Self::collect_root_idents(item, idents);
                }
            }
        }
    }

    fn classify_ident(&self, ident: &Ident, local_modules: Option<&BTreeSet<String>>) -> UseGroup {
        let name = ident.unraw().to_string();
        match name.as_str() {
            "std" | "core" | "alloc" => UseGroup::Std,
            "crate" => UseGroup::Crate,
            "self" => UseGroup::SelfModule,
            "super" => UseGroup::Super,
            _ if local_modules.is_some_and(|modules| modules.contains(&name)) => UseGroup::Crate,
            _ if self.workspace_crates.contains(&name) => UseGroup::Workspace,
            _ => UseGroup::ThirdParty,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::{report::CheckReport, source_file::SourceFile, workspace_crates::WorkspaceCrates};

    use super::UseGroupChecker;

    fn check(text: &str) -> Vec<String> {
        check_with_workspace(text, WorkspaceCrates::new(Vec::<&str>::new()))
    }

    fn check_with_workspace(text: &str, workspace: WorkspaceCrates) -> Vec<String> {
        let source = SourceFile::parse(Path::new("test.rs"), text).expect("test source must parse");
        let mut report = CheckReport::default();
        UseGroupChecker::new(&workspace).check(&source, &mut report);
        report.errors.iter().map(ToString::to_string).collect()
    }

    fn workspace_crates(names: &[&str]) -> WorkspaceCrates {
        WorkspaceCrates::new(names.iter().copied())
    }

    #[test]
    fn accepts_ordered_use_groups_with_single_blank_lines() {
        let errors = check_with_workspace(
            r#"
mod local;
use std::fmt;

use anyhow::Error;

use my_workspace_crate::Thing;

use crate::root::Item;
use local::Other;

use self::inner::Value;

use super::Parent;
"#,
            workspace_crates(&["my_workspace_crate"]),
        );

        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn rejects_out_of_order_use_groups() {
        for (text, message) in [
            ("use crate::Item;\n\nuse std::fmt;", "use group `std` must come before `crate`"),
            ("use super::Parent;\n\nuse self::inner::Value;", "use group `self` must come before `super`"),
            (
                "use my_workspace_crate::Thing;\n\nuse anyhow::Error;",
                "use group `third-party` must come before `workspace`",
            ),
        ] {
            let errors = check_with_workspace(text, workspace_crates(&["my_workspace_crate"]));
            assert!(errors.iter().any(|error| error.contains(message)), "{text}: {errors:?}");
        }
    }

    #[test]
    fn rejects_missing_or_extra_blank_lines_between_use_groups() {
        for (text, message) in [
            ("use std::fmt;\nuse anyhow::Error;", "missing blank line between `std` and `third-party` use groups"),
            (
                "use std::fmt;\n\n\nuse anyhow::Error;",
                "expected one blank line between `std` and `third-party` use groups, found 2",
            ),
            (
                "use std::fmt;\n// comment\nuse anyhow::Error;",
                "missing blank line between `std` and `third-party` use groups",
            ),
        ] {
            let errors = check(text);
            assert!(errors.iter().any(|error| error.contains(message)), "{text}: {errors:?}");
        }
    }

    #[test]
    fn accepts_attributes_and_comments_on_group_boundaries() {
        for text in ["use std::fmt;\n\n#[cfg(unix)]\nuse anyhow::Error;", "use std::fmt;\n\n// comment\nuse anyhow::Error;"] {
            let errors = check(text);
            assert!(errors.is_empty(), "{text}: {errors:?}");
        }
    }

    #[test]
    fn rejects_blank_lines_within_a_use_group() {
        for (text, message) in [
            ("use std::fmt;\n\nuse std::io;", "blank line within `std` use group"),
            ("mod local;\nuse crate::Item;\n\nuse local::Other;", "blank line within `crate` use group"),
        ] {
            let errors = check(text);
            assert!(errors.iter().any(|error| error.contains(message)), "{text}: {errors:?}");
        }
    }

    #[test]
    fn checks_each_run_separated_by_non_use_items_independently() {
        let errors = check("use crate::Item;\n\nconst VALUE: usize = 0;\n\nuse std::fmt;");
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn checks_inline_modules() {
        let errors = check("mod checked {\n    use std::fmt;\n    use anyhow::Error;\n}\n");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("missing blank line between `std` and `third-party` use groups"), "{errors:?}");
    }

    #[test]
    fn ignores_function_local_uses() {
        let errors = check("fn helper() {\n    use crate::Item;\n    use std::fmt;\n}\n");
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn measures_blank_lines_from_the_end_of_a_multiline_use() {
        let errors = check("use std::{\n    fmt,\n\n    io,\n};\nuse anyhow::Error;");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains(":6:"), "{errors:?}");
        assert!(errors[0].contains("missing blank line between `std` and `third-party` use groups"), "{errors:?}");
    }

    #[test]
    fn rejects_a_use_item_that_mixes_groups() {
        let errors = check("use {std::fmt, anyhow::Error};");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("use item mixes `std` and `third-party` groups"), "{errors:?}");
    }

    #[test]
    fn classifies_raw_identifier_local_modules_as_crate() {
        let errors = check("mod r#type;\nuse crate::Item;\nuse r#type::Other;");
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn treats_leading_colon_paths_as_external_crates() {
        let errors = check("mod local;\nuse ::local::Item;\n\nuse crate::Other;");
        assert!(errors.is_empty(), "{errors:?}");
    }
}
