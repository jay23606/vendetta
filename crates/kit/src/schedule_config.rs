//! A schedule as both apps send it to `create_schedule` and
//! `update_schedule`, which replace every field.
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// The schedule as the editor holds it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub id: String,
    pub cwd: String,
    pub tmux_session: String,
    pub prompt: String,
    pub cron: Option<String>,
    pub timezone: Option<String>,
    pub at: Option<String>,
    /// `new`, `reuse`, or `session` (resume the one named).
    pub target: String,
    pub provider: Option<String>,
    pub session_id: Option<String>,
    pub session_file: Option<String>,
}

fn some(text: &Option<String>) -> Option<&str> {
    text.as_deref().filter(|text| !text.is_empty())
}

/// Its timing (a cron and its zone, a moment, or on demand) and its target:
/// a new conversation or one reused, its provider when chosen (the server
/// picks otherwise), or the session it resumes.
pub fn config(draft: &Draft) -> Value {
    let mut value = Map::new();
    value.insert("id".into(), json!(draft.id));
    value.insert("cwd".into(), json!(draft.cwd));
    value.insert("tmux_session".into(), json!(draft.tmux_session));
    value.insert("prompt".into(), json!(draft.prompt));
    if let Some(cron) = &draft.cron {
        value.insert("cron".into(), json!(cron));
        if let Some(zone) = some(&draft.timezone) {
            value.insert("timezone".into(), json!(zone));
        }
    } else if let Some(at) = &draft.at {
        value.insert("at".into(), json!(at));
    } else {
        value.insert("on_demand".into(), json!(true));
    }
    match draft.target.as_str() {
        "new" => {
            value.insert("new".into(), json!(true));
            if let Some(provider) = some(&draft.provider) {
                value.insert("provider".into(), json!(provider));
            }
        }
        "reuse" => {
            value.insert("reuse".into(), json!(true));
            value.insert("provider".into(), json!(draft.provider));
        }
        _ => {
            value.insert("provider".into(), json!(draft.provider));
            value.insert("session_id".into(), json!(draft.session_id));
            if let Some(file) = some(&draft.session_file) {
                value.insert("session_file".into(), json!(file));
            }
        }
    }
    Value::Object(value)
}

/// [`config`] over JSON.
#[cfg_attr(feature = "ffi", uniffi::export)]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = scheduleConfig))]
pub fn schedule_config(draft: &str) -> String {
    let draft: Draft = serde_json::from_str(draft).unwrap_or_default();
    config(&draft).to_string()
}
