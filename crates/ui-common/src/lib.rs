//! Presentation code the worker, the chooser, and the plugins share: glyphs
//! and colours, agent ranking, team tags, chooser visibility records, task
//! formatting, Hyprland helpers, and per-server runtime files.

pub mod cards;
pub mod desktop;
pub mod hyprland;
pub mod icons;
pub use vendetta_protocol::process;
pub mod rank;
pub mod runtime;
pub mod safe_file;
pub mod tasks;
pub mod team;
