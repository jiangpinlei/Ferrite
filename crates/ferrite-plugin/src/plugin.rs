//! Plugin trait and hosting/rollback logic.

use crate::command::CommandRegistry;
use crate::error::PluginError;

/// Descriptive metadata for a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginManifest {
    /// Stable plugin id, for example `ferrite.text_tools`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Semantic version string.
    pub version: String,
    /// Short description shown in plugin listings.
    pub description: String,
    /// Author or organisation.
    pub author: String,
}

impl PluginManifest {
    /// Creates a manifest with an empty description and author.
    #[must_use]
    pub fn new(id: impl Into<String>, name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            version: version.into(),
            description: String::new(),
            author: String::new(),
        }
    }

    /// Sets the description.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// Sets the author.
    #[must_use]
    pub fn with_author(mut self, author: impl Into<String>) -> Self {
        self.author = author.into();
        self
    }
}

/// A native plugin that contributes commands to the host.
///
/// Plugins are generic over the host context type `C`, so the same plugin can
/// run against the real application state and against a test double.
pub trait Plugin<C> {
    /// Returns plugin metadata.
    fn manifest(&self) -> PluginManifest;

    /// Registers the plugin's commands.
    ///
    /// # Errors
    ///
    /// May return [`PluginError::DuplicateCommand`] when a contributed command
    /// id collides with an existing command. The host rolls back any commands
    /// registered by this plugin before returning the error.
    fn register(&self, registry: &mut CommandRegistry<C>) -> Result<(), PluginError>;
}

/// Owns the command registry and tracks loaded plugins and load failures.
pub struct PluginHost<C> {
    registry: CommandRegistry<C>,
    manifests: Vec<PluginManifest>,
    errors: Vec<PluginError>,
}

impl<C> Default for PluginHost<C> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C> PluginHost<C> {
    /// Creates a host with an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self {
            registry: CommandRegistry::new(),
            manifests: Vec::new(),
            errors: Vec::new(),
        }
    }

    /// Returns the shared command registry.
    #[must_use]
    pub fn registry(&self) -> &CommandRegistry<C> {
        &self.registry
    }

    /// Returns a mutable reference to the command registry (used by the host
    /// to register its own built-in commands before loading plugins).
    pub fn registry_mut(&mut self) -> &mut CommandRegistry<C> {
        &mut self.registry
    }

    /// Registers a plugin atomically: if any command registration fails, all
    /// commands contributed by that plugin are removed again.
    ///
    /// # Errors
    ///
    /// Returns the error reported by the plugin. The error is also recorded in
    /// [`PluginHost::errors`].
    pub fn register_plugin(&mut self, plugin: &dyn Plugin<C>) -> Result<(), PluginError> {
        let before = self.registry.len();
        match plugin.register(&mut self.registry) {
            Ok(()) => {
                self.manifests.push(plugin.manifest());
                Ok(())
            }
            Err(err) => {
                self.registry.truncate(before);
                self.errors.push(match &err {
                    PluginError::DuplicateCommand(id) => PluginError::DuplicateCommand(id.clone()),
                    PluginError::InvalidManifest { path, message } => {
                        PluginError::InvalidManifest {
                            path: path.clone(),
                            message: message.clone(),
                        }
                    }
                    PluginError::Io { path, source } => PluginError::Io {
                        path: path.clone(),
                        source: std::io::Error::new(source.kind(), source.to_string()),
                    },
                    PluginError::Json { path, source } => PluginError::InvalidManifest {
                        path: path.clone(),
                        message: source.to_string(),
                    },
                });
                Err(err)
            }
        }
    }

    /// Executes a command by id.
    pub fn execute(&self, id: &str, context: &mut C) -> bool {
        self.registry.execute(id, context)
    }

    /// Returns manifests of successfully loaded plugins in load order.
    #[must_use]
    pub fn manifests(&self) -> &[PluginManifest] {
        &self.manifests
    }

    /// Returns plugin load errors recorded by [`PluginHost::register_plugin`].
    #[must_use]
    pub fn errors(&self) -> &[PluginError] {
        &self.errors
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;

    struct IncrementPlugin;

    impl Plugin<i32> for IncrementPlugin {
        fn manifest(&self) -> PluginManifest {
            PluginManifest::new("test.increment", "Increment", "1.0.0")
                .with_description("Adds one")
                .with_author("Ferrite")
        }

        fn register(&self, registry: &mut CommandRegistry<i32>) -> Result<(), PluginError> {
            registry.register(Command::new(
                "plugin.increment.run",
                "Run increment",
                "Test Plugin",
                None,
                |value| *value += 1,
            ))
        }
    }

    struct PartialPlugin;

    impl Plugin<i32> for PartialPlugin {
        fn manifest(&self) -> PluginManifest {
            PluginManifest::new("test.partial", "Partial", "0.1.0")
        }

        fn register(&self, registry: &mut CommandRegistry<i32>) -> Result<(), PluginError> {
            registry.register(Command::new(
                "plugin.partial.first",
                "First",
                "Partial",
                None,
                |value| *value += 100,
            ))?;
            // Collides with the built-in command; the host must roll back `first`.
            registry.register(Command::new(
                "builtin.existing",
                "Duplicate",
                "Partial",
                None,
                |_| {},
            ))
        }
    }

    #[test]
    fn plugin_registers_commands_and_manifest() {
        let mut host: PluginHost<i32> = PluginHost::new();
        host.register_plugin(&IncrementPlugin).expect("load");
        assert_eq!(host.manifests().len(), 1);
        assert_eq!(host.manifests()[0].name, "Increment");
        assert_eq!(host.manifests()[0].description, "Adds one");
        let mut value = 41;
        assert!(host.execute("plugin.increment.run", &mut value));
        assert_eq!(value, 42);
        assert!(host.errors().is_empty());
    }

    #[test]
    fn failing_plugin_is_rolled_back_atomically() {
        let mut host: PluginHost<i32> = PluginHost::new();
        host.registry_mut()
            .register(Command::new(
                "builtin.existing",
                "Existing",
                "Builtin",
                None,
                |_| {},
            ))
            .expect("builtin");
        let err = host
            .register_plugin(&PartialPlugin)
            .expect_err("must fail on duplicate");
        assert_eq!(err.code(), "duplicate_command");
        assert!(!host.registry().contains("plugin.partial.first"));
        assert_eq!(host.registry().len(), 1);
        assert!(host.manifests().is_empty());
        assert_eq!(host.errors().len(), 1);
    }
}
