# Voice brain

The brain of a voice call (`docs/dev/plans/voice-v2.md`, "The brain" and "Brain"): it
serves `voice-brain` to the hub and the call's provider. What the model is told:
`src/prompt.md`.

## Rules

- Nothing said is kept or logged: turns, words, and actions live in memory for the call.
  Errors to peers are short codes.
- Agent text is untrusted: each piece is one marked line, its own lines indented.
- A context message's answer is never spoken and its tags never act. A message that may cut
  one unread carries it again.
- Each action runs once, never retried; a failure becomes a `failed` floor. Approvals are
  never answered by voice.

## Tests

`cargo nextest run -p vendetta-voice-brain`; `tests/voice_brain.py` (stand-ins);
`tests/voice_live.py` by hand, on your Claude login.
