//! Worker-side shared-keys registry bound to this user's data directory.

use vendetta_protocol::shared_keys::{Registry, Sharing};

/// A worker's registry reading installed plugin declarations from [`crate::data_directory`].
pub fn worker_registry() -> Registry {
    Registry::worker_in(crate::data_directory())
}

/// How the key at `path` (its dotted parts) may come from a worker's shared layer.
pub fn sharing(path: &[&str]) -> Sharing {
    worker_registry().sharing(path)
}

/// Why a worker's shared layer may not set `value` at `path`; none when it may.
pub fn refusal(path: &[String], value: &toml::Value) -> Option<String> {
    worker_registry().refusal(path, value)
}

/// `settings` with only what a worker's shared layer may set, and the keys
/// left out, which a worker logs and ignores.
pub fn keep_shareable(settings: &toml::Table) -> (toml::Table, Vec<String>) {
    worker_registry().keep_shareable(settings)
}
