//! # ferrite-plugin
//!
//! Extension surface for Ferrite.
//!
//! Two complementary mechanisms are provided:
//!
//! 1. **Commands and native plugins** ([`CommandRegistry`], [`Plugin`],
//!    [`PluginHost`]): every user-visible action is a command, so plugins
//!    automatically appear in the command palette and can be triggered by id.
//!    Plugins talk to the host through the [`PluginContext`] trait.
//! 2. **Declarative asset packs** ([`discover_asset_packs`]): directories with
//!    a `plugin.json` manifest and optional `languages/*.json` definitions that
//!    extend syntax highlighting without recompiling anything.
//!
//! ## Example
//!
//! ```
//! use ferrite_plugin::{Command, CommandRegistry};
//!
//! let mut registry: CommandRegistry<i32> = CommandRegistry::new();
//! registry.register(Command::new(
//!     "demo.double",
//!     "Double value",
//!     "Demo",
//!     None,
//!     |value| *value *= 2,
//! ))?;
//! let mut value = 21;
//! assert!(registry.execute("demo.double", &mut value));
//! assert_eq!(value, 42);
//! # Ok::<(), ferrite_plugin::PluginError>(())
//! ```

#![deny(missing_docs)]

mod command;
mod context;
mod error;
mod pack;
mod plugin;

pub use command::{Command, CommandRegistry};
pub use context::PluginContext;
pub use error::PluginError;
pub use pack::{discover_asset_packs, AssetPack, AssetPackManifest};
pub use plugin::{Plugin, PluginHost, PluginManifest};
