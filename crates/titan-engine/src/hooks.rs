//! What an app built on titan-engine adds to it, set once when the app
//! starts, before anything reads it. Each defaults to nothing, which is
//! how Benji runs; Titan sets them (`titan_core::init`).

use std::sync::OnceLock;

#[derive(Default)]
pub struct Hooks {
    /// Tools shown as a card of their own in the feed, never folded into a
    /// run of steps, and named by their `name` input.
    pub card_tools: Vec<&'static str>,
}

impl Hooks {
    pub fn is_card_tool(&self, name: &str) -> bool {
        self.card_tools.contains(&name)
    }
}

static HOOKS: OnceLock<Hooks> = OnceLock::new();

/// Set the app's hooks. Only the first call counts: false when they were
/// already set or already read.
pub fn set(hooks: Hooks) -> bool {
    HOOKS.set(hooks).is_ok()
}

/// The app's hooks; nothing when it set none.
pub fn get() -> &'static Hooks {
    HOOKS.get_or_init(Hooks::default)
}
