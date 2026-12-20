//! The plugin's `[plugins.tools]` table.
use serde::Deserialize;

/// The skills and MCP servers `vendetta skill` and `vendetta mcp` keep for every agent of yours, and the sign-ins to those servers.
#[derive(Default, Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    #[serde(rename = "enabled")]
    #[schemars(skip)]
    _enabled: Option<bool>,
    /// Where the sign-ins `vendetta mcp login` makes are kept: a vault of a
    /// provider that runs on the gateway's host and can update an item.
    /// Only `local://` does this release.
    #[schemars(extend("default" = "local://MCP"))]
    pub tokens: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_schema_is_current() {
        vendetta_protocol::plugin_settings::check_settings_schema::<Settings>("tools");
    }
}
