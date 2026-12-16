//! Telegram group bridge plugin for Vendetta: binds Telegram group chats 1:1
//! to Vendetta agents, forwarding explicit `@bot` mentions and replies to the
//! bot while delivering completed replies back to the group.

mod config;
#[cfg(test)]
mod e2e_tests;
mod resolve;
mod runtime;
mod state;
mod telegram_io;
mod ui;

pub const PLUGIN: &str = "telegram-group";

pub use config::{GroupBinding, Settings, validate};
pub use runtime::run;
