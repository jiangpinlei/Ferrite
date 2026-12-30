//! Language definitions and compiled language lookup tables.

use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::SyntaxError;

/// Semantic class assigned to a highlighted span.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenKind {
    /// Unstyled text (whitespace or unknown identifiers).
    Plain,
    /// Language keywords such as `fn`, `if` or `SELECT`.
    Keyword,
    /// Built-in or user-defined type names.
    Type,
    /// Constants and literal-like identifiers (`true`, `None`, `NULL`).
    Constant,
    /// Standard library functions and macros.
    Builtin,
    /// String and character literals.
    String,
    /// Numeric literals.
    Number,
    /// Line and block comments.
    Comment,
    /// Operators and punctuation-like symbols such as `+` or `=>`.
    Operator,
    /// Brackets, braces, parentheses, commas and semicolons.
    Punctuation,
    /// Function or method names (identifier followed by `(`).
    Function,
    /// Attributes, annotations and markup attributes.
    Attribute,
    /// Markdown headings.
    Heading,
    /// Markdown links and URLs.
    Link,
}

/// Lexer behaviour family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LanguageFlavor {
    /// Everything is plain text.
    Plain,
    /// C-like generic tokenizer with configurable comments and strings.
    #[default]
    Generic,
    /// Line-oriented Markdown highlighting.
    Markdown,
    /// HTML/XML tag and comment highlighting.
    Markup,
}

/// Folding strategy used for a language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FoldStyle {
    /// Folding is disabled for this language.
    None,
    /// Fold `{ ... }`, `[ ... ]` and `( ... )` blocks.
    #[default]
    Brace,
    /// Fold blocks by leading indentation (Python, YAML, Makefile).
    Indent,
    /// Fold matching XML/HTML tags.
    Markup,
    /// Fold Markdown sections by heading level.
    Markdown,
}

/// Block comment delimiters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockComment {
    /// Opening delimiter, for example `/*`.
    pub start: String,
    /// Closing delimiter, for example `*/`.
    pub end: String,
    /// Whether nested block comments are recognised (as in Rust).
    #[serde(default)]
    pub nested: bool,
}

/// Serializable description of a language.
///
/// External language packs are JSON files with this shape. Every field except
/// `id` and `name` is optional thanks to `#[serde(default)]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LanguageDefinition {
    /// Stable identifier, for example `rust`.
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Lower-case file extensions without the leading dot.
    pub extensions: Vec<String>,
    /// Exact file names (case-insensitive) such as `Dockerfile`.
    pub filenames: Vec<String>,
    /// Lexer family.
    pub flavor: LanguageFlavor,
    /// Tokens that start a line comment.
    pub line_comments: Vec<String>,
    /// Optional block comment delimiters.
    pub block_comment: Option<BlockComment>,
    /// Reserved words highlighted as [`TokenKind::Keyword`].
    pub keywords: Vec<String>,
    /// Type names highlighted as [`TokenKind::Type`].
    pub types: Vec<String>,
    /// Constants highlighted as [`TokenKind::Constant`].
    pub constants: Vec<String>,
    /// Built-ins highlighted as [`TokenKind::Builtin`].
    pub builtins: Vec<String>,
    /// Match keywords case-insensitively (useful for SQL).
    pub case_insensitive: bool,
    /// Single-character string delimiters, for example `["\"", "'"]`.
    pub string_delimiters: Vec<String>,
    /// Recognise Python-style triple-quoted strings across lines.
    pub triple_quotes: bool,
    /// Preferred indentation width in spaces, when different from the global
    /// default (for example 2 for JSON/YAML and 4 for Rust/Python).
    pub indent_width: Option<usize>,
    /// Whether indentation should be written with tab characters.
    pub indent_with_tabs: bool,
    /// Folding strategy used by the editor for this language.
    pub fold: FoldStyle,
}

impl Default for LanguageDefinition {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            extensions: Vec::new(),
            filenames: Vec::new(),
            flavor: LanguageFlavor::Generic,
            line_comments: Vec::new(),
            block_comment: None,
            keywords: Vec::new(),
            types: Vec::new(),
            constants: Vec::new(),
            builtins: Vec::new(),
            case_insensitive: false,
            string_delimiters: Vec::new(),
            triple_quotes: false,
            indent_width: None,
            indent_with_tabs: false,
            fold: FoldStyle::Brace,
        }
    }
}

impl LanguageDefinition {
    /// Validates the definition and normalises extensions to lower case.
    ///
    /// # Errors
    ///
    /// Returns [`SyntaxError::InvalidDefinition`] for empty ids, duplicate
    /// extensions, multi-character string delimiters, or empty delimiters.
    pub fn validate(&self) -> Result<(), SyntaxError> {
        if self.id.trim().is_empty() {
            return Err(SyntaxError::InvalidDefinition(
                "language id must not be empty".to_owned(),
            ));
        }
        if self.name.trim().is_empty() {
            return Err(SyntaxError::InvalidDefinition(format!(
                "language `{}` must have a display name",
                self.id
            )));
        }
        for delimiter in &self.string_delimiters {
            let mut chars = delimiter.chars();
            let Some(first) = chars.next() else {
                return Err(SyntaxError::InvalidDefinition(format!(
                    "language `{}` has an empty string delimiter",
                    self.id
                )));
            };
            if chars.next().is_some() || first == '\n' || first == '\r' {
                return Err(SyntaxError::InvalidDefinition(format!(
                    "language `{}` has invalid string delimiter {delimiter:?}",
                    self.id
                )));
            }
        }
        if let Some(block) = &self.block_comment {
            if block.start.is_empty() || block.end.is_empty() {
                return Err(SyntaxError::InvalidDefinition(format!(
                    "language `{}` has an empty block comment delimiter",
                    self.id
                )));
            }
        }
        Ok(())
    }

    fn normalised(mut self) -> Self {
        self.id = self.id.trim().to_lowercase();
        for ext in &mut self.extensions {
            *ext = ext.trim().trim_start_matches('.').to_lowercase();
        }
        self.extensions.retain(|ext| !ext.is_empty());
        self.filenames = self
            .filenames
            .iter()
            .map(|name| name.trim().to_lowercase())
            .filter(|name| !name.is_empty())
            .collect();
        self
    }
}

/// A validated language with precomputed lookup sets.
#[derive(Debug, Clone)]
pub struct Language {
    pub(crate) definition: LanguageDefinition,
    pub(crate) keywords: HashSet<String>,
    pub(crate) types: HashSet<String>,
    pub(crate) constants: HashSet<String>,
    pub(crate) builtins: HashSet<String>,
}

impl Language {
    /// Compiles a validated definition into a language.
    ///
    /// # Errors
    ///
    /// Returns [`SyntaxError::InvalidDefinition`] when validation fails.
    pub fn compile(definition: LanguageDefinition) -> Result<Self, SyntaxError> {
        definition.validate()?;
        let definition = definition.normalised();
        let normalise = |words: &[String]| -> HashSet<String> {
            words
                .iter()
                .map(|word| {
                    if definition.case_insensitive {
                        word.to_lowercase()
                    } else {
                        word.clone()
                    }
                })
                .collect()
        };
        let keywords = normalise(&definition.keywords);
        let types = normalise(&definition.types);
        let constants = normalise(&definition.constants);
        let builtins = normalise(&definition.builtins);
        Ok(Self {
            definition,
            keywords,
            types,
            constants,
            builtins,
        })
    }

    /// Returns the underlying definition.
    #[must_use]
    pub fn definition(&self) -> &LanguageDefinition {
        &self.definition
    }

    /// Returns the language id.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.definition.id
    }

    /// Returns the display name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.definition.name
    }

    /// Returns the configured file extensions.
    #[must_use]
    pub fn extensions(&self) -> &[String] {
        &self.definition.extensions
    }

    /// Returns the preferred indentation width in spaces, if one is set.
    #[must_use]
    pub fn indent_width(&self) -> Option<usize> {
        self.definition.indent_width
    }

    /// Returns whether indentation should use tab characters.
    #[must_use]
    pub fn indent_with_tabs(&self) -> bool {
        self.definition.indent_with_tabs
    }

    /// Returns the folding strategy of this language.
    #[must_use]
    pub fn fold_style(&self) -> FoldStyle {
        self.definition.fold
    }

    /// Returns `true` if `path` matches this language by exact name or extension.
    ///
    /// # Examples
    ///
    /// ```
    /// use ferrite_syntax::LanguageRegistry;
    /// use std::path::Path;
    ///
    /// let registry = LanguageRegistry::with_builtins();
    /// let rust = registry.detect(Path::new("src/main.rs")).expect("rust");
    /// assert_eq!(rust.id(), "rust");
    /// ```
    #[must_use]
    pub fn matches_path(&self, path: &Path) -> bool {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_lowercase();
            if self
                .definition
                .filenames
                .iter()
                .any(|known| known == &lower)
            {
                return true;
            }
        }
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            let lower = ext.to_lowercase();
            return self
                .definition
                .extensions
                .iter()
                .any(|known| known == &lower);
        }
        false
    }

    /// Classifies an identifier according to the language tables.
    pub(crate) fn classify_identifier(&self, identifier: &str) -> Option<TokenKind> {
        let owned;
        let key: &str = if self.definition.case_insensitive {
            owned = identifier.to_lowercase();
            &owned
        } else {
            identifier
        };
        if self.keywords.contains(key) {
            Some(TokenKind::Keyword)
        } else if self.types.contains(key) {
            Some(TokenKind::Type)
        } else if self.constants.contains(key) {
            Some(TokenKind::Constant)
        } else if self.builtins.contains(key) {
            Some(TokenKind::Builtin)
        } else {
            None
        }
    }
}
