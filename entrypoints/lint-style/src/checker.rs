use std::{
    collections::BTreeSet,
    ffi::OsStr,
    path::{Path, PathBuf},
};

use syn::{Item, spanned::Spanned as _};
use walkdir::WalkDir;

use crate::{
    config::Config,
    marker::{Marker, MarkerKey, MarkerKind},
    report::CheckReport,
    source_file::SourceFile,
    sql_use::SqlUseFinder,
    test_code::{TestCfg, TestPaths},
    test_hook::TestHookFinder,
    use_group::UseGroupChecker,
    workspace_crates::WorkspaceCrates,
};

pub struct Checker {
    base: PathBuf,
    config: Config,
}

impl Checker {
    pub fn new(base: impl AsRef<Path>, config: Config) -> Self {
        Self {
            base: base.as_ref().to_path_buf(),
            config,
        }
    }

    pub fn run(self) -> anyhow::Result<CheckReport> {
        let workspace_crates = WorkspaceCrates::load(&self.base)?;
        let use_group_checker = UseGroupChecker::new(&workspace_crates);
        let mut sources = Vec::new();
        let mut test_paths = TestPaths::default();
        let mut walker = WalkDir::new(&self.base).sort_by_file_name().into_iter();

        while let Some(entry) = walker.next() {
            let entry = entry?;
            let path = entry.path();

            if entry.file_type().is_dir() {
                if path != self.base && self.config.is_excluded(path) {
                    walker.skip_current_dir();
                }
                continue;
            }
            if !entry.file_type().is_file() || path.extension() != Some(OsStr::new("rs")) {
                continue;
            }
            if self.config.is_excluded(path) {
                continue;
            }

            let source = SourceFile::read(path, &self.base)?;
            test_paths.collect(path, source.ast());
            sources.push((path.to_path_buf(), source));
        }

        let mut report = CheckReport::default();
        for (path, source) in &sources {
            Self::check_source(source, test_paths.contains(path), &use_group_checker, &mut report);
        }
        Ok(report)
    }

    fn check_source(source: &SourceFile, is_test: bool, use_group_checker: &UseGroupChecker<'_>, report: &mut CheckReport) {
        let mut consumed_markers = BTreeSet::new();
        Self::check_items(source, &source.ast().items, is_test, &mut consumed_markers, report);
        if !is_test {
            Self::check_test_hooks(source, &mut consumed_markers, report);
            Self::check_sql_uses(source, &mut consumed_markers, report);
        }
        use_group_checker.check(source, report);

        for (line, marker) in source.markers() {
            if consumed_markers.contains(line) {
                continue;
            }
            let message = match marker {
                Ok(_) => "marker is not attached to a checked free function, test hook, or use of SQL".to_string(),
                Err(error) => format!("invalid omnius-lint marker: {error}"),
            };
            report.errors.push(source.error(*line, message));
        }
    }

    fn check_items(source: &SourceFile, items: &[Item], in_test_scope: bool, consumed_markers: &mut BTreeSet<usize>, report: &mut CheckReport) {
        for item in items {
            match item {
                Item::Fn(function) => {
                    if in_test_scope || TestCfg::is_test_only(&function.attrs) || function.sig.ident == "main" {
                        continue;
                    }
                    let line = function.sig.fn_token.span().start().line;
                    let subject = format!("fn {}", function.sig.ident);
                    let Some((marker_line, marker)) = source.marker_above(line, MarkerKey::FreeFn) else {
                        report.errors.push(source.error(line, format!("unmarked free function: {subject}")));
                        continue;
                    };
                    consumed_markers.insert(marker_line);
                    match marker {
                        Ok(marker) => Self::record_marker(source, line, &subject, marker, report),
                        Err(error) => report.errors.push(source.error(marker_line, format!("invalid omnius-lint marker: {error}"))),
                    }
                }
                Item::Mod(module) => {
                    let nested_test_scope = in_test_scope || TestCfg::is_test_only(&module.attrs);
                    if let Some((_, nested_items)) = &module.content {
                        Self::check_items(source, nested_items, nested_test_scope, consumed_markers, report);
                    }
                }
                _ => {}
            }
        }
    }

    fn check_test_hooks(source: &SourceFile, consumed_markers: &mut BTreeSet<usize>, report: &mut CheckReport) {
        for line in TestHookFinder::find(source.ast()) {
            let subject = format!("test hook `{}`", source.line(line));
            let Some((marker_line, marker)) = source.marker_above(line, MarkerKey::TestHook) else {
                report.errors.push(source.error(line, format!("test-only code in production: {subject}")));
                continue;
            };
            let first_use = consumed_markers.insert(marker_line);
            match marker {
                Ok(marker) => Self::record_marker(source, line, &subject, marker, report),
                Err(error) if first_use => report.errors.push(source.error(marker_line, format!("invalid omnius-lint marker: {error}"))),
                Err(_) => {}
            }
        }
    }

    /// Checks the SQL outside repo types. One marker above a function, or above its `impl`, covers all the SQL in it.
    fn check_sql_uses(source: &SourceFile, consumed_markers: &mut BTreeSet<usize>, report: &mut CheckReport) {
        for sql in SqlUseFinder::find(source.ast()) {
            let marker = [sql.function_line, sql.impl_line]
                .into_iter()
                .flatten()
                .find_map(|line| source.marker_above(line, MarkerKey::Sql).map(|marker| (line, marker)));
            let Some((line, (marker_line, marker))) = marker else {
                report
                    .errors
                    .push(source.error(sql.line, format!("SQL outside a `*Repo` type: `{}`", source.line(sql.line))));
                continue;
            };
            if !consumed_markers.insert(marker_line) {
                continue;
            }
            match marker {
                Ok(marker) => Self::record_marker(source, line, &format!("SQL in `{}`", source.line(line)), marker, report),
                Err(error) => report.errors.push(source.error(marker_line, format!("invalid omnius-lint marker: {error}"))),
            }
        }
    }

    fn record_marker(source: &SourceFile, line: usize, subject: &str, marker: &Marker, report: &mut CheckReport) {
        match marker.kind() {
            MarkerKind::Allow => report.allow_count += 1,
            MarkerKind::Debt => report.debts.push(source.debt(line, format!("{subject} -- {}", marker.reason()))),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::{config::Config, source_file::SourceFile, use_group::UseGroupChecker, workspace_crates::WorkspaceCrates};

    use super::{CheckReport, Checker};

    fn check(text: &str) -> CheckReport {
        let source = SourceFile::parse(Path::new("test.rs"), text).expect("test source must parse");
        let workspace_crates = WorkspaceCrates::new(Vec::<&str>::new());
        let use_group_checker = UseGroupChecker::new(&workspace_crates);
        let mut report = CheckReport::default();
        Checker::check_source(&source, false, &use_group_checker, &mut report);
        report
    }

    #[test]
    fn accepts_allow_and_reports_debt_without_error() {
        let report = check(
            r#"
// omnius-lint:allow(free-fn) OS boundary
fn allowed() {}

// omnius-lint:debt(free-fn) move to Owner in a separate refactor
fn debt() {}
"#,
        );

        assert!(report.errors.is_empty());
        assert_eq!(report.allow_count, 1);
        assert_eq!(report.debts.len(), 1);
    }

    #[test]
    fn reports_the_declaration_line_of_a_finding() {
        let report = check(
            r#"
fn first() {}

fn second() {}
"#,
        );

        assert_eq!(report.errors.len(), 2);
        assert!(report.errors[0].to_string().contains(":2:"));
        assert!(report.errors[1].to_string().contains(":4:"));
    }

    #[test]
    fn rejects_unmarked_function() {
        let report = check("fn helper() {}");
        assert_eq!(report.errors.len(), 1);
        assert!(report.errors[0].to_string().contains("unmarked free function"));
    }

    #[test]
    fn rejects_invalid_marker_without_duplicate_unmarked_error() {
        let report = check(
            r#"
// omnius-lint:allow(unknown) reason
fn helper() {}
"#,
        );
        assert_eq!(report.errors.len(), 1);
        assert!(report.errors[0].to_string().contains("unknown marker key"));
    }

    #[test]
    fn rejects_unused_marker() {
        let report = check("// omnius-lint:allow(free-fn) no function follows");
        assert_eq!(report.errors.len(), 1);
        assert!(report.errors[0].to_string().contains("not attached"));
    }

    #[test]
    fn excludes_main_and_test_functions() {
        let report = check(
            r#"
fn main() {}

#[test]
fn unit_test() {}
"#,
        );
        assert!(report.errors.is_empty());
    }

    #[test]
    fn checks_functions_that_are_not_test_only() {
        let report = check(
            r#"
#[cfg(not(test))]
fn helper() {}
"#,
        );
        let errors: Vec<String> = report.errors.iter().map(ToString::to_string).collect();
        assert!(errors.iter().any(|error| error.contains("unmarked free function: fn helper")), "{errors:?}");
    }

    #[test]
    fn checks_inline_modules_but_excludes_inline_test_modules() {
        let report = check(
            r#"
mod checked {
    fn helper() {}
}

#[cfg(test)]
mod tests {
    fn helper() {}
}
"#,
        );
        assert_eq!(report.errors.len(), 1);
        assert!(report.errors[0].to_string().contains("fn helper"));
    }

    #[test]
    fn rejects_unmarked_test_hooks_and_reports_marked_ones_as_debt() {
        let report = check(
            r#"
struct Store {
    #[cfg(test)]
    failures: usize,
    // omnius-lint:debt(test-hook) replace with a fake
    #[cfg(test)]
    pause: usize,
}
"#,
        );
        assert_eq!(report.errors.len(), 1);
        assert!(report.errors[0].to_string().contains(":3: [error] test-only code in production"));
        assert_eq!(report.debts.len(), 1);
        assert!(report.debts[0].to_string().contains("replace with a fake"));
    }

    #[test]
    fn finds_both_markers_of_a_function_that_is_a_free_function_and_a_hook() {
        let report = check(
            r#"
// omnius-lint:allow(free-fn) OS boundary
// omnius-lint:debt(test-hook) remove the test build variant
#[cfg(not(test))]
fn helper() {}
"#,
        );
        assert!(report.errors.is_empty());
        assert_eq!((report.allow_count, report.debts.len()), (1, 1));
    }

    #[test]
    fn reports_an_invalid_marker_of_a_free_function_that_is_a_hook_once() {
        let report = check(
            r#"
// omnius-lint:debt(unknown) reason
#[cfg(not(test))]
fn helper() {}
"#,
        );
        assert_eq!(report.errors.len(), 1);
        assert!(report.errors[0].to_string().contains("unknown marker key"));
    }

    #[test]
    fn rejects_unmarked_sql_and_accepts_one_marker_for_a_function_or_an_impl() {
        let report = check(
            r#"
impl Service {
    fn unmarked() {
        sqlx::query("");
    }

    // omnius-lint:debt(sql) move to ServiceRepo
    fn marked() {
        sqlx::query("");
        sqlx::query("");
    }
}

// omnius-lint:allow(sql) runs the migrations of every repo
impl Migrator {
    fn first() {
        sqlx::query("");
    }

    fn second() {
        sqlx::query("");
    }
}
"#,
        );
        let errors: Vec<String> = report.errors.iter().map(ToString::to_string).collect();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains(":4: [error] SQL outside a `*Repo` type"), "{errors:?}");
        assert_eq!((report.allow_count, report.debts.len()), (1, 1));
    }

    #[test]
    fn rejects_a_sql_marker_where_no_sql_runs() {
        let report = check("// omnius-lint:allow(sql) reason\nimpl UserRepo { fn a() { sqlx::query(\"\"); } }");
        assert_eq!(report.errors.len(), 1);
        assert!(report.errors[0].to_string().contains("not attached"));
    }

    #[test]
    fn treats_files_of_test_modules_and_integration_tests_as_test_code() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        for (path, text) in [
            ("lint-style.toml", ""),
            ("Cargo.toml", ""),
            ("src/lib.rs", "mod cache;\nmod store;"),
            ("src/store.rs", "#[cfg(test)]\nmod tests;"),
            ("src/cache.rs", "#[cfg(test)]\nmod tests { mod fixtures; }"),
            ("src/cache/tests/fixtures.rs", "fn helper() {}"),
            ("src/store/tests.rs", "mod nested;\nfn helper() {}"),
            ("src/store/tests/nested.rs", "fn helper() {}"),
            ("tests/integration.rs", "fn helper() {}"),
        ] {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().expect("a file has a parent"))?;
            std::fs::write(path, text)?;
        }

        let report = Checker::new(dir.path(), Config::load(dir.path())?).run()?;

        let errors: Vec<String> = report.errors.iter().map(ToString::to_string).collect();
        assert!(errors.is_empty(), "{errors:?}");
        Ok(())
    }
}
