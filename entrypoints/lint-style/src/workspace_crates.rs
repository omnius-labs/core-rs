use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail};
use serde::Deserialize;

pub struct WorkspaceCrates {
    names: BTreeSet<String>,
}

#[derive(Deserialize)]
struct Manifest {
    package: Option<Package>,
    workspace: Option<Workspace>,
}

impl Manifest {
    fn read(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).with_context(|| format!("failed to read {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("failed to parse {}", path.display()))
    }
}

#[derive(Deserialize)]
struct Package {
    name: String,
}

#[derive(Deserialize)]
struct Workspace {
    #[serde(default)]
    members: Vec<String>,
    #[serde(default)]
    exclude: Vec<String>,
}

impl WorkspaceCrates {
    pub fn load(base: &Path) -> Result<Self> {
        let manifest = Manifest::read(&base.join("Cargo.toml"))?;
        let mut names = Vec::new();
        if let Some(package) = &manifest.package {
            names.push(package.name.clone());
        }
        if let Some(workspace) = &manifest.workspace {
            let excluded = Self::expand_patterns(base, &workspace.exclude)?;
            for pattern in &workspace.members {
                let mut matched = false;
                for member in Self::expand_pattern(base, pattern)? {
                    let manifest_path = member.join("Cargo.toml");
                    if !manifest_path.is_file() {
                        continue;
                    }
                    matched = true;
                    if excluded.iter().any(|excluded| member.starts_with(excluded)) {
                        continue;
                    }
                    let member_manifest = Manifest::read(&manifest_path)?;
                    if let Some(package) = &member_manifest.package {
                        names.push(package.name.clone());
                    }
                }
                if !matched {
                    bail!("workspace member pattern `{pattern}` matched no packages");
                }
            }
        }
        Ok(Self::new(names))
    }

    pub fn new<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        Self {
            names: names.into_iter().map(|name| Self::normalize_crate_name(name.as_ref())).collect(),
        }
    }

    pub fn contains(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    fn normalize_crate_name(name: &str) -> String {
        name.replace('-', "_")
    }

    fn expand_patterns(base: &Path, patterns: &[String]) -> Result<BTreeSet<PathBuf>> {
        let mut paths = BTreeSet::new();
        for pattern in patterns {
            paths.extend(Self::expand_pattern(base, pattern)?);
        }
        Ok(paths)
    }

    fn expand_pattern(base: &Path, pattern: &str) -> Result<Vec<PathBuf>> {
        let joined = base.join(pattern);
        let pattern_text = joined
            .to_str()
            .with_context(|| format!("workspace path pattern is not valid UTF-8: {}", joined.display()))?;
        glob::glob(pattern_text)
            .with_context(|| format!("invalid workspace path pattern `{pattern}`"))?
            .map(|entry| entry.with_context(|| format!("failed to expand workspace path pattern `{pattern}`")))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::WorkspaceCrates;

    #[test]
    fn loads_workspace_member_names_through_patterns_and_excludes() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        std::fs::write(
            dir.path().join("Cargo.toml"),
            r#"
[workspace]
members = ["crates/*"]
exclude = ["crates/ignored"]
"#,
        )?;
        for (path, name) in [
            ("crates/tool/Cargo.toml", "my-tool"),
            ("crates/other/Cargo.toml", "other-crate"),
            ("crates/ignored/Cargo.toml", "ignored-crate"),
        ] {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().expect("a file has a parent"))?;
            std::fs::write(path, format!("[package]\nname = \"{name}\"\n"))?;
        }
        std::fs::write(dir.path().join("crates/README.md"), "not a package")?;

        let crates = WorkspaceCrates::load(dir.path())?;

        assert!(crates.contains("my_tool"));
        assert!(crates.contains("other_crate"));
        assert!(!crates.contains("ignored_crate"));
        Ok(())
    }
}
