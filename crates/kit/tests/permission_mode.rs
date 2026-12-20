//! A permission mode's words in the composer's settings line.
use vendetta_kit::words::permission_mode_label;

#[test]
fn names_read_as_words() {
    let label = |mode: &str| permission_mode_label(mode);
    assert_eq!(label("default"), None);
    assert_eq!(label(""), None);
    assert_eq!(label("acceptEdits").as_deref(), Some("accept edits"));
    assert_eq!(label("bypassPermissions").as_deref(), Some("bypass"));
    assert_eq!(label("plan").as_deref(), Some("plan"));
    assert_eq!(label("dontAsk").as_deref(), Some("don't ask"));
    assert_eq!(label("auto").as_deref(), Some("auto"));
    assert_eq!(label("some_new-mode").as_deref(), Some("some new mode"));
    assert_eq!(label("readOnly").as_deref(), Some("read only"));
}
