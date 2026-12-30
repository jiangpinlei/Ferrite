//! Language registry: built-ins, lookup by id and extension, and loading of
//! external language packs.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::builtins;
use crate::error::{LanguageLoadReport, SyntaxError};
use crate::language::{Language, LanguageDefinition};

/// Collection of registered languages.
#[derive(Debug, Clone, Default)]
pub struct LanguageRegistry {
    languages: Vec<Language>,
    index: HashMap<String, usize>,
}

impl LanguageRegistry {
    /// Creates an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a registry pre-populated with all built-in languages.
    #[must_use]
    pub fn with_builtins() -> Self {
        let mut registry = Self::new();
        for definition in builtins::definitions() {
            if let Err(err) = registry.register(definition) {
                log::error!("failed to compile built-in language: {err}");
            }
        }
        registry
    }

    /// Registers a new language.
    ///
    /// # Errors
    ///
    /// Returns [`SyntaxError::InvalidDefinition`] for invalid definitions and
    /// [`SyntaxError::DuplicateLanguage`] when the id is already taken.
    pub fn register(&mut self, definition: LanguageDefinition) -> Result<(), SyntaxError> {
        let language = Language::compile(definition)?;
        if self.index.contains_key(language.id()) {
            return Err(SyntaxError::DuplicateLanguage(language.id().to_owned()));
        }
        self.insert(language);
        Ok(())
    }

    /// Registers a language, replacing any existing language with the same id.
    ///
    /// This is used for external language packs that intentionally customise a
    /// built-in language.
    ///
    /// # Errors
    ///
    /// Returns [`SyntaxError::InvalidDefinition`] for invalid definitions.
    pub fn register_or_replace(
        &mut self,
        definition: LanguageDefinition,
    ) -> Result<(), SyntaxError> {
        let language = Language::compile(definition)?;
        let id = language.id().to_owned();
        if let Some(existing) = self.index.get(&id).copied() {
            if let Some(slot) = self.languages.get_mut(existing) {
                *slot = language;
            }
        } else {
            self.insert(language);
        }
        Ok(())
    }

    fn insert(&mut self, language: Language) {
        let id = language.id().to_owned();
        let position = self.languages.len();
        self.languages.push(language);
        self.index.insert(id, position);
    }

    /// Loads every `*.json` language definition in `dir` (non-recursive).
    ///
    /// Files are processed in sorted file-name order so the resulting registry
    /// is deterministic. Invalid files are reported in the returned report and
    /// do not prevent other files from loading.
    #[must_use]
    pub fn load_language_dir(&mut self, dir: &Path) -> LanguageLoadReport {
        let mut report = LanguageLoadReport::default();
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(source) => {
                report.errors.push(SyntaxError::Io {
                    path: dir.to_path_buf(),
                    source,
                });
                return report;
            }
        };
        let mut files: Vec<PathBuf> = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => {
                    let path = entry.path();
                    if path.is_file()
                        && path
                            .extension()
                            .and_then(|ext| ext.to_str())
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                    {
                        files.push(path);
                    }
                }
                Err(source) => report.errors.push(SyntaxError::Io {
                    path: dir.to_path_buf(),
                    source,
                }),
            }
        }
        files.sort();

        for path in files {
            let bytes = match fs::read(&path) {
                Ok(bytes) => bytes,
                Err(source) => {
                    report.errors.push(SyntaxError::Io {
                        path: path.clone(),
                        source,
                    });
                    continue;
                }
            };
            let definition: LanguageDefinition = match serde_json::from_slice(&bytes) {
                Ok(definition) => definition,
                Err(source) => {
                    report.errors.push(SyntaxError::Json {
                        path: path.clone(),
                        source,
                    });
                    continue;
                }
            };
            match self.register_or_replace(definition) {
                Ok(()) => report.loaded += 1,
                Err(err) => report.errors.push(err),
            }
        }
        report
    }

    /// Finds a language by id (case-insensitive).
    #[must_use]
    pub fn find(&self, id: &str) -> Option<&Language> {
        let key = id.to_lowercase();
        self.index
            .get(&key)
            .and_then(|position| self.languages.get(*position))
    }

    /// Returns the plain-text fallback language, if registered.
    #[must_use]
    pub fn plain_text(&self) -> Option<&Language> {
        self.find("plain")
    }

    /// Detects the language for a file path using exact names and extensions.
    #[must_use]
    pub fn detect(&self, path: &Path) -> Option<&Language> {
        self.languages
            .iter()
            .find(|language| language.matches_path(path))
    }

    /// Returns all registered languages in registration order.
    #[must_use]
    pub fn languages(&self) -> &[Language] {
        &self.languages
    }

    /// Returns the number of registered languages.
    #[must_use]
    pub fn len(&self) -> usize {
        self.languages.len()
    }

    /// Returns `true` when no languages are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.languages.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ferrite-syntax-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn builtins_include_common_languages() {
        let registry = LanguageRegistry::with_builtins();
        assert!(registry.len() >= 15);
        assert_eq!(registry.find("rust").map(Language::name), Some("Rust"));
        assert_eq!(registry.find("RUST").map(Language::id), Some("rust"));
        assert_eq!(registry.plain_text().map(Language::id), Some("plain"));
        assert!(registry.find("does-not-exist").is_none());
    }

    #[test]
    fn detects_languages_by_extension_and_filename() {
        let registry = LanguageRegistry::with_builtins();
        assert_eq!(
            registry.detect(Path::new("src/main.rs")).map(Language::id),
            Some("rust")
        );
        assert_eq!(
            registry.detect(Path::new("README.MD")).map(Language::id),
            Some("markdown")
        );
        assert_eq!(
            registry.detect(Path::new("app.tsx")).map(Language::id),
            Some("typescript")
        );
        assert_eq!(
            registry.detect(Path::new("data.JSON")).map(Language::id),
            Some("json")
        );
        assert_eq!(
            registry.detect(Path::new(".bashrc")).map(Language::id),
            Some("shell")
        );
        assert!(registry.detect(Path::new("file.unknownext")).is_none());
    }

    #[test]
    fn detects_json_family_and_special_filenames() {
        let registry = LanguageRegistry::with_builtins();
        for path in [
            "package.json",
            "tsconfig.jsonc",
            "settings.json5",
            "events.jsonl",
            "events.ndjson",
            "world.geojson",
            "manifest.webmanifest",
            "trace.har",
            "nb.ipynb",
            ".eslintrc",
            "composer.lock",
        ] {
            assert_eq!(
                registry.detect(Path::new(path)).map(Language::id),
                Some("json"),
                "{path}"
            );
        }
        assert_eq!(
            registry.detect(Path::new("Cargo.lock")).map(Language::id),
            Some("toml")
        );
        assert_eq!(
            registry.detect(Path::new("Dockerfile")).map(Language::id),
            Some("dockerfile")
        );
        assert_eq!(
            registry.detect(Path::new("Makefile")).map(Language::id),
            Some("makefile")
        );
        assert_eq!(
            registry.detect(Path::new(".env")).map(Language::id),
            Some("ini")
        );
        for (path, id) in [
            ("Main.cs", "csharp"),
            ("build.gradle.kts", "kotlin"),
            ("index.php", "php"),
            ("script.ps1", "powershell"),
            ("run.bat", "batch"),
            ("deploy.yaml", "yaml"),
        ] {
            assert_eq!(
                registry.detect(Path::new(path)).map(Language::id),
                Some(id),
                "{path}"
            );
        }
    }

    #[test]
    fn languages_carry_indent_and_folding_profiles() {
        let registry = LanguageRegistry::with_builtins();
        let json = registry.find("json").expect("json");
        assert_eq!(json.indent_width(), Some(2));
        assert_eq!(json.fold_style(), crate::FoldStyle::Brace);
        let yaml = registry.find("yaml").expect("yaml");
        assert_eq!(yaml.indent_width(), Some(2));
        assert_eq!(yaml.fold_style(), crate::FoldStyle::Indent);
        let go = registry.find("go").expect("go");
        assert!(go.indent_with_tabs());
        let markdown = registry.find("markdown").expect("markdown");
        assert_eq!(markdown.fold_style(), crate::FoldStyle::Markdown);
        let html = registry.find("html").expect("html");
        assert_eq!(html.fold_style(), crate::FoldStyle::Markup);
        let plain = registry.find("plain").expect("plain");
        assert_eq!(plain.fold_style(), crate::FoldStyle::None);
    }

    #[test]
    fn duplicate_registration_is_rejected() {
        let mut registry = LanguageRegistry::new();
        let def = LanguageDefinition {
            id: "demo".to_owned(),
            name: "Demo".to_owned(),
            ..LanguageDefinition::default()
        };
        registry.register(def.clone()).expect("first");
        let err = registry.register(def).expect_err("duplicate");
        assert_eq!(err.code(), "duplicate_language");
        assert!(matches!(err, SyntaxError::DuplicateLanguage(id) if id == "demo"));
    }

    #[test]
    fn invalid_definitions_are_reported() {
        let mut registry = LanguageRegistry::new();
        let err = registry
            .register(LanguageDefinition::default())
            .expect_err("empty id must fail");
        assert_eq!(err.code(), "invalid_definition");

        let err = registry
            .register(LanguageDefinition {
                id: "bad".to_owned(),
                name: "Bad".to_owned(),
                string_delimiters: vec!["xx".to_owned()],
                ..LanguageDefinition::default()
            })
            .expect_err("multi-char delimiter must fail");
        assert_eq!(err.code(), "invalid_definition");
    }

    #[test]
    fn loads_language_pack_and_reports_bad_files() {
        let dir = temp_dir("pack");
        let valid = r##"{
            "id": "log",
            "name": "Log File",
            "extensions": ["log"],
            "line_comments": ["#"],
            "keywords": ["ERROR", "WARN", "INFO"],
            "case_insensitive": true,
            "string_delimiters": ["\""]
        }"##;
        fs::write(dir.join("log.json"), valid).expect("write valid");
        fs::write(dir.join("broken.json"), "{ not json").expect("write invalid");
        fs::write(dir.join("ignored.txt"), "not json").expect("write txt");

        let mut registry = LanguageRegistry::with_builtins();
        let report = registry.load_language_dir(&dir);
        assert_eq!(report.loaded, 1);
        assert_eq!(report.errors.len(), 1);
        assert_eq!(report.errors[0].code(), "json_error");
        let log = registry.find("log").expect("log language");
        assert_eq!(
            registry.detect(Path::new("app.log")).map(Language::id),
            Some("log")
        );
        assert_eq!(log.definition().line_comments, vec!["#".to_owned()]);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn missing_language_directory_is_reported() {
        let mut registry = LanguageRegistry::new();
        let missing = std::env::temp_dir().join("ferrite-syntax-definitely-missing-dir");
        let report = registry.load_language_dir(&missing);
        assert_eq!(report.loaded, 0);
        assert_eq!(report.errors.len(), 1);
        assert_eq!(report.errors[0].code(), "io_error");
    }
}
