---
title: Telegram group
summary: Bind a Telegram group to a Vendetta agent on mentions and replies
category: Phone and chat
platforms: linux, macos
requires: A Telegram bot token and group chat IDs
docs: using/messaging
turn-on: `[plugins.telegram-group]`
---

Bind Telegram group chats 1:1 to Vendetta agents. Mention `@<bot>` or reply to one of the bot's messages to prompt the bound agent; replies come back in the group with Markdown formatting, and `/status` and `/help` answer locally. Manage bindings in `config.toml` or from Settings and each chat's menu.
