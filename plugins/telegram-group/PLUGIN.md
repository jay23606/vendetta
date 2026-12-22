---
title: Telegram group
summary: Bind a Telegram group to a Vendetta agent on mentions and replies
category: Phone and chat
platforms: linux, macos
requires: A Telegram bot token and group chat IDs
docs: using/messaging
turn-on: `[plugins.telegram-group]`
---

Bind Telegram group chats 1:1 to Vendetta agents. To prompt the bound agent, mention `@<bot>`, or reply to one of the bot's messages or to your own message that was addressed to it; replies come back in the group with Markdown formatting, and `/status` and `/help` answer locally. Bindings live in `config.toml`.
