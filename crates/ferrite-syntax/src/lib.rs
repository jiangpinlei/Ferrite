//! # ferrite-syntax
//!
//! Data-driven, line-oriented syntax highlighting for Ferrite.
//!
//! The crate ships a built-in registry of common languages, a lexer that only
//! touches the lines it is given, and support for loading additional language
//! definitions from JSON files at runtime (language packs).
//!
//! ## Example
//!
//! ```
//! use ferrite_syntax::{lex_line, LanguageRegistry, LexerState, TokenKind};
//!
//! let registry = LanguageRegistry::with_builtins();
//! let python = registry.find("python").expect("python is built in");
//! let mut state = LexerState::new();
//! let line = "def greet(name): return f\"hi {name}\"";
//! let spans = lex_line(python, line, &mut state);
//! assert!(spans.iter().any(|span| span.kind == TokenKind::Keyword));
//! ```

#![deny(missing_docs)]

mod builtins;
mod error;
mod language;
mod lexer;
mod registry;

pub use error::{LanguageLoadReport, SyntaxError};
pub use language::{
    BlockComment, FoldStyle, Language, LanguageDefinition, LanguageFlavor, TokenKind,
};
pub use lexer::{lex_line, LexerState, TokenSpan};
pub use registry::LanguageRegistry;
