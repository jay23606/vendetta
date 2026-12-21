//! Plugin UI's readers (docs/dev/plugin-ui.md): re-exports the pure
//! readers from `vendetta-plugin-ui` and wraps them for the apps' FFI and
//! WebAssembly `*_json` calls; cases: `fixtures/kit/ui_read.json`.

use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
pub use vendetta_plugin_ui::read::{
    ASK_FIELDS, Ask, COPY_MAX, Choice, Contribution, Field, Icon, NodeAction, On, PickOption,
    STATUS_MOST, Segment, Status, ToggleRow, URL_MAX, ask, ask_context, by_name, contributions,
    cut, icon, node_actions, on, pick_options, segments, setting_source, status, toggle_row,
    web_url,
};

// MARK: Over JSON, as the apps call them

fn read<T: Serialize>(input: &str, reader: impl FnOnce(&Value) -> T) -> String {
    let value = serde_json::from_str::<Value>(input).unwrap_or(Value::Null);
    serde_json::to_string(&reader(&value)).unwrap_or_else(|_| "null".into())
}

/// [`on`]: the click as the plugin writes it, or `null`.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_on"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiOn))]
pub fn on_json(on_value: &str) -> String {
    read(on_value, on)
}

/// [`status`] of a contribution's `status`, or `null`.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_status"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiStatus))]
pub fn status_json(status_value: &str) -> String {
    read(status_value, status)
}

/// [`contributions`] of a `ui` frame's `contributions`.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_contributions"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiContributions))]
pub fn contributions_json(list: &str) -> String {
    read(list, contributions)
}

/// [`ask`], or `null`.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_ask"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiAsk))]
pub fn ask_json(ask_value: &str) -> String {
    read(ask_value, ask)
}

/// [`ask_context`] for an ask's fields as [`ask`] read them, the typed text (`{ID: text}`) and
/// switches (`{ID: bool}`): the context, or `null`.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_ask_context"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiAskContext))]
pub fn ask_context_json(fields: &str, typed: &str, switches: &str) -> String {
    let fields: Vec<Field> = serde_json::from_str(fields).unwrap_or_default();
    let typed: HashMap<String, String> = serde_json::from_str(typed).unwrap_or_default();
    let switches: HashMap<String, bool> = serde_json::from_str(switches).unwrap_or_default();
    serde_json::to_string(&ask_context(&fields, &typed, &switches)).unwrap_or_default()
}
