//! Entrypoint for the `vendetta-harness-codex` plugin binary.

use std::process::ExitCode;

fn main() -> ExitCode {
    vendetta_harness::run(&vendetta_harness_codex::Codex)
}
