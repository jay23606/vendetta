//! Shared chats as both apps word them (docs/app-protocol.md, "Shared
//! projects"), following the iOS kit.

/// A shared chat's composer note while the sharer's Vendetta does not answer;
/// none for one's own chat or a reachable sharer.
#[cfg_attr(feature = "ffi", uniffi::export(name = "sharing_composer_note"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = sharingComposerNote))]
pub fn composer_note(by: &str, linked: bool) -> Option<String> {
    (!linked).then(|| format!("{by}'s Vendetta is not reachable. What shows is the last it sent."))
}

/// "Shared by Georgi".
pub fn shared_label(by: &str) -> String {
    format!("Shared by {by}")
}

/// "Georgi's Vendetta is not reachable", while it is not.
#[cfg_attr(feature = "ffi", uniffi::export(name = "sharing_state_note"))]
pub fn shared_state_note(by: &str, linked: bool) -> Option<String> {
    (!linked).then(|| format!("{by}'s Vendetta is not reachable"))
}

#[cfg_attr(feature = "ffi", uniffi::export(name = "sharing_accessibility"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = sharingAccessibility))]
pub fn shared_accessibility(by: &str, linked: bool) -> String {
    match shared_state_note(by, linked) {
        Some(note) => format!("Shared by {by}, {note}"),
        None => shared_label(by),
    }
}

/// A link's state in words.
pub fn peer_state_label(state: &str) -> &'static str {
    if state == "linked" {
        "Linked"
    } else {
        "Not reachable"
    }
}

/// Whether this person may do `action` in a chat: everything in their own; in
/// a shared one, driving it (prompts, answers, interrupts, commands, `/photo`,
/// resuming, starting agents) while the sharer answers, and their own mute,
/// snooze, settle, pins, status, and terminal; never what stays the sharer's.
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = sharingAllows))]
#[cfg_attr(feature = "ffi", uniffi::export(name = "sharing_allows"))]
pub fn allows(shared: Option<bool>, action: &str) -> bool {
    let Some(linked) = shared else {
        return true;
    };
    match action {
        "send" | "answer" | "interrupt" | "commands" | "photo" | "resume" | "create" | "voice" => {
            linked
        }
        "mute" | "unmute" | "pin" | "unpin" | "status" | "terminal" | "open" | "snooze"
        | "unsnooze" | "settle" | "unsettle" => true,
        _ => false,
    }
}
