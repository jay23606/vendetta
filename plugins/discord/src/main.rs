//! Entrypoint for the `vendetta-discord` messaging plugin binary.

fn main() {
    vendetta_chat_router::plugin::main(
        vendetta_discord::PLUGIN,
        "Discord",
        env!("CARGO_PKG_VERSION"),
        vendetta_discord::validate,
        vendetta_discord::start,
    );
}
