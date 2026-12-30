//! Command registry powering menus, shortcuts and the command palette.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use crate::error::PluginError;

type Handler<C> = Arc<dyn Fn(&mut C) + Send + Sync>;

/// A named action that can be executed by the host.
pub struct Command<C> {
    id: String,
    title: String,
    category: String,
    shortcut: Option<String>,
    handler: Handler<C>,
}

impl<C> fmt::Debug for Command<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Command")
            .field("id", &self.id)
            .field("title", &self.title)
            .field("category", &self.category)
            .field("shortcut", &self.shortcut)
            .finish_non_exhaustive()
    }
}

impl<C> Command<C> {
    /// Creates a command.
    ///
    /// `id` should be namespaced (for example `file.save` or
    /// `plugin.text_tools.statistics`). `shortcut` is only a display hint for
    /// the command palette; actual key bindings are installed by the host.
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        category: impl Into<String>,
        shortcut: Option<&str>,
        handler: impl Fn(&mut C) + Send + Sync + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            category: category.into(),
            shortcut: shortcut.map(str::to_owned),
            handler: Arc::new(handler),
        }
    }

    /// Returns the unique command id.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the human-readable title shown in menus and the palette.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the category used to group commands in the palette.
    #[must_use]
    pub fn category(&self) -> &str {
        &self.category
    }

    /// Returns the shortcut hint, if any.
    #[must_use]
    pub fn shortcut(&self) -> Option<&str> {
        self.shortcut.as_deref()
    }
}

/// Ordered collection of commands with O(1) lookup by id.
pub struct CommandRegistry<C> {
    commands: Vec<Command<C>>,
    index: HashMap<String, usize>,
}

impl<C> fmt::Debug for CommandRegistry<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommandRegistry")
            .field("commands", &self.commands.len())
            .finish()
    }
}

impl<C> Default for CommandRegistry<C> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C> CommandRegistry<C> {
    /// Creates an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self {
            commands: Vec::new(),
            index: HashMap::new(),
        }
    }

    /// Registers a command.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::DuplicateCommand`] if another command already
    /// uses the same id.
    pub fn register(&mut self, command: Command<C>) -> Result<(), PluginError> {
        let id = command.id.clone();
        if self.index.contains_key(&id) {
            return Err(PluginError::DuplicateCommand(id));
        }
        let position = self.commands.len();
        self.commands.push(command);
        self.index.insert(id, position);
        Ok(())
    }

    /// Looks up a command by id.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Command<C>> {
        self.index
            .get(id)
            .and_then(|position| self.commands.get(*position))
    }

    /// Returns `true` if a command with `id` is registered.
    #[must_use]
    pub fn contains(&self, id: &str) -> bool {
        self.index.contains_key(id)
    }

    /// Executes the command registered under `id`.
    ///
    /// Returns `true` when a command was found and executed.
    pub fn execute(&self, id: &str, context: &mut C) -> bool {
        match self.get(id) {
            Some(command) => {
                (command.handler)(context);
                true
            }
            None => false,
        }
    }

    /// Iterates over commands in registration order.
    pub fn iter(&self) -> impl Iterator<Item = &Command<C>> {
        self.commands.iter()
    }

    /// Returns the number of registered commands.
    #[must_use]
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// Returns `true` when no commands are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Removes commands from `len` onwards, rebuilding the lookup index.
    pub(crate) fn truncate(&mut self, len: usize) {
        self.commands.truncate(len);
        self.index.clear();
        for (position, command) in self.commands.iter().enumerate() {
            self.index.insert(command.id.clone(), position);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_and_executes_commands_in_order() {
        let mut registry = CommandRegistry::new();
        registry
            .register(Command::new(
                "test.inc",
                "Increment",
                "Test",
                Some("Ctrl+I"),
                |value: &mut i32| *value += 1,
            ))
            .expect("register inc");
        registry
            .register(Command::new(
                "test.double",
                "Double",
                "Test",
                None,
                |value: &mut i32| *value *= 2,
            ))
            .expect("register double");
        assert_eq!(registry.len(), 2);
        assert!(registry.contains("test.inc"));
        assert!(registry.execute("test.inc", &mut 2));
        assert!(registry.execute("test.double", &mut 3));
        assert!(!registry.execute("missing", &mut 3));
        assert_eq!(
            registry.iter().map(Command::id).collect::<Vec<_>>(),
            vec!["test.inc", "test.double"]
        );
        let inc = registry.get("test.inc").expect("command");
        assert_eq!(inc.title(), "Increment");
        assert_eq!(inc.category(), "Test");
        assert_eq!(inc.shortcut(), Some("Ctrl+I"));
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let mut registry: CommandRegistry<()> = CommandRegistry::new();
        registry
            .register(Command::new("dup", "One", "Test", None, |_| {}))
            .expect("first");
        let err = registry
            .register(Command::new("dup", "Two", "Test", None, |_| {}))
            .expect_err("duplicate");
        assert_eq!(err.code(), "duplicate_command");
        assert_eq!(registry.len(), 1);
    }
}
