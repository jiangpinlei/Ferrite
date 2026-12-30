//! Declarative asset packs: plugin manifests, language files and data assets.
//!
//! An asset pack is a directory containing `plugin.json` plus optional
//! sub-directories such as `languages/`. Packs require no compilation and can
//! be dropped into the user's `plugins/` directory.

use std::fs;
use std::path::{Path, PathBuf};

use ferrite_syntax::{LanguageLoadReport, LanguageRegistry};
use serde::{Deserialize, Serialize};

use crate::error::PluginError;

/// Manifest stored in `<pack>/plugin.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetPackManifest {
    /// Stable pack id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Semantic version string.
    pub version: String,
    /// Short description.
    #[serde(default)]
    pub description: String,
    /// Author or organisation.
    #[serde(default)]
    pub author: String,
    /// Whether the pack is enabled.
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_enabled() -> bool {
    true
}

impl AssetPackManifest {
    fn validate(&self, path: &Path) -> Result<(), PluginError> {
        if self.id.trim().is_empty() {
            return Err(PluginError::InvalidManifest {
                path: path.to_path_buf(),
                message: "pack id must not be empty".to_owned(),
            });
        }
        if self.name.trim().is_empty() {
            return Err(PluginError::InvalidManifest {
                path: path.to_path_buf(),
                message: "pack name must not be empty".to_owned(),
            });
        }
        if self.version.trim().is_empty() {
            return Err(PluginError::InvalidManifest {
                path: path.to_path_buf(),
                message: "pack version must not be empty".to_owned(),
            });
        }
        Ok(())
    }
}

/// A discovered asset pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetPack {
    /// Directory containing `plugin.json`.
    pub root: PathBuf,
    /// Parsed manifest.
    pub manifest: AssetPackManifest,
}

impl AssetPack {
    /// Returns the optional directory containing JSON language definitions.
    #[must_use]
    pub fn languages_dir(&self) -> PathBuf {
        self.root.join("languages")
    }

    /// Loads every `*.json` language file in `languages/` into `registry`.
    ///
    /// Returns `None` when the pack has no `languages/` directory.
    #[must_use]
    pub fn load_languages(&self, registry: &mut LanguageRegistry) -> Option<LanguageLoadReport> {
        let dir = self.languages_dir();
        if dir.is_dir() {
            Some(registry.load_language_dir(&dir))
        } else {
            None
        }
    }
}

/// Scans `dir` for asset packs (sub-directories with a valid `plugin.json`).
///
/// Packs are returned in sorted directory-name order. Bad manifests are
/// reported in the error vector and skipped.
#[must_use]
pub fn discover_asset_packs(dir: &Path) -> (Vec<AssetPack>, Vec<PluginError>) {
    let mut packs = Vec::new();
    let mut errors = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(source) => {
            errors.push(PluginError::Io {
                path: dir.to_path_buf(),
                source,
            });
            return (packs, errors);
        }
    };
    let mut candidates: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    candidates.sort();
    for root in candidates {
        let manifest_path = root.join("plugin.json");
        if !manifest_path.is_file() {
            continue;
        }
        let bytes = match fs::read(&manifest_path) {
            Ok(bytes) => bytes,
            Err(source) => {
                errors.push(PluginError::Io {
                    path: manifest_path,
                    source,
                });
                continue;
            }
        };
        let manifest: AssetPackManifest = match serde_json::from_slice(&bytes) {
            Ok(manifest) => manifest,
            Err(source) => {
                errors.push(PluginError::Json {
                    path: manifest_path,
                    source,
                });
                continue;
            }
        };
        if let Err(err) = manifest.validate(&manifest_path) {
            errors.push(err);
            continue;
        }
        packs.push(AssetPack { root, manifest });
    }
    (packs, errors)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ferrite-plugin-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn discovers_packs_sorted_and_loads_languages() {
        let root = temp_dir("packs");
        let pack = root.join("sample");
        fs::create_dir_all(pack.join("languages")).expect("create pack");
        fs::write(
            pack.join("plugin.json"),
            r#"{"id":"sample","name":"Sample Pack","version":"1.0.0","description":"demo"}"#,
        )
        .expect("manifest");
        fs::write(
            pack.join("languages").join("log.json"),
            r#"{"id":"log","name":"Log","extensions":["log"],"keywords":["ERROR","INFO"]}"#,
        )
        .expect("language");

        let (packs, errors) = discover_asset_packs(&root);
        assert!(errors.is_empty());
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0].manifest.id, "sample");
        assert!(packs[0].manifest.enabled);

        let mut registry = LanguageRegistry::with_builtins();
        let report = packs[0]
            .load_languages(&mut registry)
            .expect("languages dir");
        assert_eq!(report.loaded, 1);
        assert!(report.errors.is_empty());
        assert!(registry.find("log").is_some());
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn bad_manifest_is_reported_and_skipped() {
        let root = temp_dir("badpack");
        let pack = root.join("bad");
        fs::create_dir_all(&pack).expect("create pack");
        fs::write(
            pack.join("plugin.json"),
            r#"{"id":"","name":"","version":""}"#,
        )
        .expect("manifest");
        let (packs, errors) = discover_asset_packs(&root);
        assert!(packs.is_empty());
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].code(), "invalid_manifest");
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn missing_directory_is_reported() {
        let missing = std::env::temp_dir().join("ferrite-plugin-missing-pack-dir");
        let (packs, errors) = discover_asset_packs(&missing);
        assert!(packs.is_empty());
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].code(), "io_error");
    }
}
