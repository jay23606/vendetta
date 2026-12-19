//! Which patch results settle a live edit as failed.

use super::*;
use serde_json::json;
use vendetta_harness::Plugin;

fn output(kind: &str, text: &str) -> serde_json::Value {
    json!({"type": "response_item", "payload": {"type": kind, "call_id": "c1", "output": text}})
}

#[test]
fn a_patch_that_did_not_apply_is_failed_and_one_that_did_is_not() {
    let failed = output(
        "custom_tool_call_output",
        "apply_patch verification failed: Failed to find expected lines in a.rs:\nx",
    );
    assert_eq!(Codex.failed(&failed), ["c1"]);
    let applied = output(
        "custom_tool_call_output",
        "{\"output\":\"Success. Updated the following files:\\nM a.rs\\n\",\"metadata\":{\"exit_code\":0}}",
    );
    assert!(Codex.failed(&applied).is_empty());
    let exited = output(
        "function_call_output",
        "Chunk ID: 1\nProcess exited with code 2\nOutput:\nboom",
    );
    assert_eq!(Codex.failed(&exited), ["c1"]);
    let clean = output(
        "function_call_output",
        "Process exited with code 0\nOutput:\n",
    );
    assert!(Codex.failed(&clean).is_empty());
}

#[test]
fn a_tools_output_is_unwrapped_from_codexs_json() {
    let wrapped = output(
        "custom_tool_call_output",
        "{\"output\":\"Success. Updated\\nM a.rs\\n\",\"metadata\":{\"exit_code\":0}}",
    );
    assert_eq!(
        Codex.result_text(&wrapped, "c1").as_deref(),
        Some("Success. Updated\nM a.rs\n")
    );
    let plain = output("function_call_output", "Chunk\nProcess exited with code 0");
    assert_eq!(
        Codex.result_text(&plain, "c1").as_deref(),
        Some("Chunk\nProcess exited with code 0")
    );
    assert_eq!(Codex.result_text(&plain, "other"), None);
}
