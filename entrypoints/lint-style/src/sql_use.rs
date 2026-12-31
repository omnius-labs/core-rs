use std::collections::BTreeSet;

use proc_macro2::{TokenStream, TokenTree};
use syn::{
    Attribute, ExprPath, ImplItemFn, Item, ItemFn, ItemImpl, ItemUse, Macro, Path, Type, UseTree,
    spanned::Spanned as _,
    visit::{self, Visit},
};

use crate::test_code::TestCfg;

/// The suffix of the name of a type that may run SQL.
const REPO_SUFFIX: &str = "Repo";

/// A place outside a repo type that runs SQL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SqlUse {
    /// The line that names the `sqlx` query function, macro, or builder.
    pub line: usize,
    /// The line of the `fn` around it, above which a marker for that function goes.
    pub function_line: Option<usize>,
    /// The line of the `impl` around it, above which a marker for the whole block goes.
    pub impl_line: Option<usize>,
}

/// Finds the SQL that production code runs outside the `impl` blocks of types whose names end in `Repo`.
///
/// It reads names and does not resolve types, so it sees `sqlx::query*`, `sqlx::raw_sql`, and `sqlx::QueryBuilder`, by path or imported,
/// and not a transaction begun by a method call.
pub struct SqlUseFinder {
    /// The names that the file imports for running SQL, such as `query_as`.
    imported: BTreeSet<String>,
    /// The names that `sqlx` itself has in the file.
    crates: BTreeSet<String>,
    /// Whether the file imports everything that `sqlx` has at its root.
    imports_all: bool,
    function_line: Option<usize>,
    impl_line: Option<usize>,
    uses: BTreeSet<SqlUse>,
}

impl SqlUseFinder {
    /// Returns every use, in order of its line.
    pub fn find(file: &syn::File) -> BTreeSet<SqlUse> {
        let mut imports = SqlImports::default();
        imports.visit_file(file);
        let mut finder = Self {
            imported: imports.names,
            crates: imports.crates,
            imports_all: imports.imports_all,
            function_line: None,
            impl_line: None,
            uses: BTreeSet::new(),
        };
        finder.visit_file(file);
        finder.uses
    }

    fn is_entry(name: &str) -> bool {
        name == "query" || name.starts_with("query_") || name == "raw_sql" || name == "QueryBuilder"
    }

    fn runs_sql(&self, segments: &[String]) -> bool {
        match segments {
            [first, rest @ ..] if self.crates.contains(first) => rest.iter().any(|name| Self::is_entry(name)),
            [first, ..] => self.imported.contains(first) || (self.imports_all && Self::is_entry(first)),
            [] => false,
        }
    }

    fn segments(path: &Path) -> Vec<String> {
        path.segments.iter().map(|segment| segment.ident.to_string()).collect()
    }

    fn record(&mut self, line: usize) {
        self.uses.insert(SqlUse {
            line,
            function_line: self.function_line,
            impl_line: self.impl_line,
        });
    }

    /// Looks for paths inside the tokens of a macro, which are not part of the syntax tree.
    fn scan_tokens(&mut self, tokens: TokenStream) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        let mut index = 0;
        while index < tokens.len() {
            match &tokens[index] {
                TokenTree::Group(group) => self.scan_tokens(group.stream()),
                TokenTree::Ident(first) => {
                    let follows_dot = index.checked_sub(1).is_some_and(|previous| Self::is_punct(&tokens[previous], '.'));
                    let mut segments = vec![first.to_string()];
                    while let [colon, second_colon, TokenTree::Ident(next), ..] = &tokens[index + 1..]
                        && Self::is_punct(colon, ':')
                        && Self::is_punct(second_colon, ':')
                    {
                        segments.push(next.to_string());
                        index += 3;
                    }
                    // A bare name can also be a variable or a field, so it counts only when it is called or continues with `::`.
                    let is_used = segments.len() > 1
                        || match tokens.get(index + 1) {
                            Some(TokenTree::Group(_)) => true,
                            Some(token) => Self::is_punct(token, ':') || Self::is_punct(token, '!'),
                            None => false,
                        };
                    if !follows_dot && is_used && self.runs_sql(&segments) {
                        self.record(first.span().start().line);
                    }
                }
                _ => {}
            }
            index += 1;
        }
    }

    fn is_punct(token: &TokenTree, expected: char) -> bool {
        matches!(token, TokenTree::Punct(punct) if punct.as_char() == expected)
    }

    fn is_repo(item: &ItemImpl) -> bool {
        match item.self_ty.as_ref() {
            Type::Path(path) => path.path.segments.last().is_some_and(|segment| segment.ident.to_string().ends_with(REPO_SUFFIX)),
            _ => false,
        }
    }

    fn is_test_only(item: &Item) -> bool {
        let attrs: &[Attribute] = match item {
            Item::Const(item) => &item.attrs,
            Item::Fn(item) => &item.attrs,
            Item::Impl(item) => &item.attrs,
            Item::Mod(item) => &item.attrs,
            Item::Static(item) => &item.attrs,
            _ => &[],
        };
        TestCfg::is_test_only(attrs)
    }
}

impl<'ast> Visit<'ast> for SqlUseFinder {
    fn visit_item(&mut self, item: &'ast Item) {
        if !Self::is_test_only(item) {
            visit::visit_item(self, item);
        }
    }

    fn visit_item_impl(&mut self, item: &'ast ItemImpl) {
        if Self::is_repo(item) {
            return;
        }
        let outer = (self.function_line.take(), self.impl_line.replace(item.impl_token.span().start().line));
        visit::visit_item_impl(self, item);
        (self.function_line, self.impl_line) = outer;
    }

    fn visit_item_fn(&mut self, item: &'ast ItemFn) {
        let outer = self.function_line.replace(item.sig.fn_token.span().start().line);
        visit::visit_item_fn(self, item);
        self.function_line = outer;
    }

    fn visit_impl_item_fn(&mut self, item: &'ast ImplItemFn) {
        if TestCfg::is_test_only(&item.attrs) {
            return;
        }
        let outer = self.function_line.replace(item.sig.fn_token.span().start().line);
        visit::visit_impl_item_fn(self, item);
        self.function_line = outer;
    }

    fn visit_expr_path(&mut self, item: &'ast ExprPath) {
        if self.runs_sql(&Self::segments(&item.path)) {
            self.record(item.span().start().line);
        }
        visit::visit_expr_path(self, item);
    }

    fn visit_macro(&mut self, item: &'ast Macro) {
        if self.runs_sql(&Self::segments(&item.path)) {
            self.record(item.span().start().line);
        } else {
            self.scan_tokens(item.tokens.clone());
        }
    }
}

/// The names that the `use` declarations of a file give to `sqlx` and to what runs SQL in it.
struct SqlImports {
    names: BTreeSet<String>,
    crates: BTreeSet<String>,
    imports_all: bool,
}

impl Default for SqlImports {
    fn default() -> Self {
        Self {
            names: BTreeSet::new(),
            crates: BTreeSet::from(["sqlx".to_string()]),
            imports_all: false,
        }
    }
}

impl SqlImports {
    /// Collects the names under `sqlx::`.
    fn collect(&mut self, tree: &UseTree) {
        match tree {
            UseTree::Path(path) => self.collect(&path.tree),
            UseTree::Group(group) => group.items.iter().for_each(|tree| self.collect(tree)),
            UseTree::Name(name) if SqlUseFinder::is_entry(&name.ident.to_string()) => {
                self.names.insert(name.ident.to_string());
            }
            UseTree::Rename(rename) if rename.ident == "self" => {
                self.crates.insert(rename.rename.to_string());
            }
            UseTree::Rename(rename) if SqlUseFinder::is_entry(&rename.ident.to_string()) => {
                self.names.insert(rename.rename.to_string());
            }
            _ => {}
        }
    }

    fn collect_root(&mut self, tree: &UseTree) {
        match tree {
            UseTree::Path(path) if path.ident == "sqlx" => {
                self.imports_all |= matches!(*path.tree, UseTree::Glob(_));
                self.collect(&path.tree);
            }
            UseTree::Rename(rename) if rename.ident == "sqlx" => {
                self.crates.insert(rename.rename.to_string());
            }
            UseTree::Group(group) => group.items.iter().for_each(|tree| self.collect_root(tree)),
            _ => {}
        }
    }
}

impl<'ast> Visit<'ast> for SqlImports {
    fn visit_item_use(&mut self, item: &'ast ItemUse) {
        self.collect_root(&item.tree);
    }
}

#[cfg(test)]
mod tests {
    use super::SqlUseFinder;

    fn lines(text: &str) -> Vec<usize> {
        let file = syn::parse_file(text).expect("test source must parse");
        SqlUseFinder::find(&file).into_iter().map(|sql| sql.line).collect()
    }

    #[test]
    fn finds_every_way_to_name_a_query() {
        for (name, text) in [
            ("function", "impl A { fn a() {\nsqlx::query(\"\"); } }"),
            ("typed function", "impl A { fn a() {\nsqlx::query_as::<_, B>(\"\"); } }"),
            ("raw SQL", "impl A { fn a() {\nsqlx::raw_sql(\"\"); } }"),
            ("macro", "impl A { fn a() {\nsqlx::query!(\"\"); } }"),
            ("builder", "impl A { fn a() {\nsqlx::QueryBuilder::new(\"\"); } }"),
            ("function passed on", "impl A { fn a() { b(\nsqlx::query) } }"),
            ("imported function", "use sqlx::{Row, query_scalar}; impl A { fn a() {\nquery_scalar(\"\"); } }"),
            ("renamed import", "use sqlx::query as run; impl A { fn a() {\nrun(\"\"); } }"),
            ("imported builder", "use sqlx::QueryBuilder; impl A { fn a() {\nQueryBuilder::new(\"\"); } }"),
            ("rename in a group", "use sqlx::{QueryBuilder, query as run}; impl A { fn a() {\nrun(\"\"); } }"),
            (
                "builder in a group",
                "use sqlx::{QueryBuilder, query as run}; impl A { fn a() {\nQueryBuilder::new(\"\"); } }",
            ),
            ("group at the root", "use {sqlx::{query as run}, std::fmt}; impl A { fn a() {\nrun(\"\"); } }"),
            ("glob import", "use sqlx::*; impl A { fn a() {\nquery_as(\"\"); } }"),
            ("renamed crate", "use sqlx as db; impl A { fn a() {\ndb::query(\"\"); } }"),
            ("macro tokens", "impl A { fn a() { join!(\nsqlx::query(\"\")); } }"),
            ("imported function in macro tokens", "use sqlx::query; impl A { fn a() { join!(\nquery(\"\")); } }"),
            ("free function", "fn a() {\nsqlx::query(\"\"); }"),
            ("closure in a static", "static A: B = B::new(||\nsqlx::query(\"\"));"),
        ] {
            assert_eq!(lines(text), [2], "{name}");
        }
    }

    #[test]
    fn ignores_what_does_not_run_sql() {
        for (name, text) in [
            (
                "types and errors",
                "use sqlx::SqlitePool; impl From<sqlx::Error> for A { fn from(e: sqlx::Error) -> Self { sqlx::Error::RowNotFound; } }",
            ),
            (
                "a pool handed on",
                "impl A { async fn new(db: sqlx::SqlitePool) { sqlx::SqlitePool::connect(\"\"); B::open(db); } }",
            ),
            ("a query of another crate", "impl A { fn a() { query(\"\"); other::query(\"\"); self.query(\"\"); } }"),
            ("a glob import of the traits", "use sqlx::prelude::*; impl A { fn a() { query(\"\"); } }"),
            ("a variable in macro tokens", "use sqlx::query; impl A { fn a() { info!(query, a.query()); } }"),
        ] {
            assert_eq!(lines(text), [0; 0], "{name}");
        }
    }

    #[test]
    fn allows_sql_in_repo_types_and_test_code() {
        for (name, text) in [
            ("repo", "impl UserRepo { fn a() { sqlx::query(\"\"); } }"),
            ("trait of a repo", "impl Users for repo::UserRepo { fn a() { sqlx::query(\"\"); } }"),
            ("generic repo", "impl<T> UserRepo<T> { fn a() { sqlx::query(\"\"); } }"),
            ("test module", "#[cfg(all(test, feature = \"a\"))] mod tests { fn a() { sqlx::query(\"\"); } }"),
            ("test function", "#[tokio::test] async fn a() { sqlx::query(\"\"); }"),
        ] {
            assert_eq!(lines(text), [0; 0], "{name}");
        }
        assert_eq!(lines("impl Repository { fn a() {\nsqlx::query(\"\"); } }"), [2], "the name must end in `Repo`");
    }
}
