//! The owner's library of skills and MCP servers (docs/skills-and-tools.md):
//! a skill's files and their content hash (`files`), the secret scan and
//! limits applied before one enters (`scan`), the read-only content-addressed
//! store (`store`), the wire frames that carry them (`wire`), finding skills in a fetched folder (`discover`), the
//! entries and manifest the coordinator keeps and pushes (`entries`), and
//! the stdio bridge (`mcp_bridge`).
pub mod cli;
pub mod discover;
pub mod entries;
pub mod files;
pub mod import;
pub mod mcp;
pub mod mcp_bridge;
pub mod scan;
pub mod source;
pub mod store;
pub mod wire;

pub use files::File;
