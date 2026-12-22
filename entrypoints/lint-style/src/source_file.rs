use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};

use crate::marker::{Marker, MarkerKey};

pub struct SourceFile {
    display_path: PathBuf,
    lines: Vec<String>,
    ast: syn::File,
    markers: BTreeMap<usize, Result<Marker, String>>,
}

impl SourceFile {
    pub fn read(path: &Path, base: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).with_context(|| format!("failed to read {}", path.display()))?;
        let display_path = path.strip_prefix(base).unwrap_or(path);
        Self::parse(display_path, &text)
    }

    pub fn parse(display_path: &Path, text: &str) -> Result<Self> {
        let ast = syn::parse_file(text).with_context(|| format!("failed to parse {}", display_path.display()))?;
        let lines: Vec<String> = text.lines().map(str::to_string).collect();
        let markers = lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| Marker::parse(line).map(|marker| (index + 1, marker)))
            .collect();

        Ok(Self {
            display_path: display_path.to_path_buf(),
            lines,
            ast,
            markers,
        })
    }

    pub fn ast(&self) -> &syn::File {
        &self.ast
    }

    pub fn display_path(&self) -> &Path {
        &self.display_path
    }

    pub fn markers(&self) -> &BTreeMap<usize, Result<Marker, String>> {
        &self.markers
    }

    pub fn line(&self, line: usize) -> &str {
        line.checked_sub(1).and_then(|index| self.lines.get(index)).map_or("", |text| text.trim())
    }

    /// Finds the marker of `key` above a declaration, passing over attributes, doc comments, and markers of other keys.
    pub fn marker_above(&self, line: usize, key: MarkerKey) -> Option<(usize, &Result<Marker, String>)> {
        let mut index = line.checked_sub(1)?;
        while index > 0 {
            if let Some(marker) = self.markers.get(&index) {
                match marker {
                    Ok(other) if other.key() != key => {
                        index -= 1;
                        continue;
                    }
                    _ => return Some((index, marker)),
                }
            }
            let trimmed = self.lines.get(index - 1)?.trim();
            if trimmed.is_empty() || trimmed.starts_with("#[") || trimmed.starts_with("#![") || trimmed.starts_with("///") || trimmed.starts_with("//!") {
                index -= 1;
                continue;
            }
            return None;
        }
        None
    }
}
