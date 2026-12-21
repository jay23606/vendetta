//! Entry point for the `vendetta-telegram-group` plugin.

fn main() {
    vendetta_protocol_rt::run_main("vendetta-telegram-group", vendetta_telegram_group::run);
}
