---
title: Design rules
description: The look the web client and the iPhone app keep, for contributors who change a screen or add one.
---

This page is for contributors who touch the apps' interface. It states the rules the existing screens follow, with the tokens that carry them.

The interface is dense and neutral: a few greys, hairlines, one family of type, and small corners. Colour on screen always means something.

## Where the values live

| Surface | File |
| --- | --- |
| Web tokens | `web/src/styles/tokens.css` |
| Web primitives | `web/src/styles/controls.css`, `agent.css`, `quiet.css` |
| iPhone tokens and primitives | `ios/App/Sources/Views/Quiet.swift` |

The two sets hold the same colours. Change a value in both, and use a token in place of a literal. Where the two apps behave differently, the iPhone app is the reference and the web client follows.

## Colour

### Surfaces and ink

| Web | iPhone | Use |
| --- | --- | --- |
| `--bg` | | The app's ground: the rail and the chat list |
| `--panel` | `paper` | The panel or screen a view sits on |
| `--rise`, `--float` | `paper2` | What is raised: cards, menus, dialogs, the message box |
| `--fill` | `paper3` | A selected row, a track, code |
| `--line` | `rule`, `rule2` | Hairlines and a card's edge |
| `--ink` | `ink` | Titles, what an agent says, values |
| `--ink-2` | `ink2` | Second lines, where an agent runs, controls at rest |
| `--ink-3` | `muted` | Times, counts, section labels |

Dark and light have the same steps. The theme follows the system unless the owner picks one. Depth comes from the steps and from hairlines; only what floats has a shadow.

A primary button is ink with the panel's colour on it, or the app colour when the owner chose one. One button in a group is primary; the rest are outlined.

### What colour may mean

| Hue | Means |
| --- | --- |
| A state tone | What an agent is doing |
| Blue, `--mine` | What the owner wrote, and links |
| Teal, `--code-ink` | Inline code |
| A tool's kind, `--kind-*` | What a tool call does, on its icon: reads, edits, the web, other agents, thinking. A command stays grey |
| Green and red lines | Added and removed lines |
| A project's colour | Which project something belongs to, where several mix. There are 12, the same on every surface |
| The app colour | The one the owner chose in Settings |

Provider marks and code highlighting have colours of their own. A new element that wants colour to stand out gets size, weight, or position instead.

### States

A state is a circle with a sign cut into it. The tones match the terminal chooser's and mean the same everywhere:

| Tone | State | Sign |
| --- | --- | --- |
| `live`, green | Working | An arc that turns; with a dot in it, its team works |
| `ready`, blue | Ready for the next prompt | A check |
| `ask`, amber | A question is open | ? |
| `alarm`, red | An approval is needed, or something failed | ! |
| `limit`, orange | At its provider's usage limit | A clock |
| `quiet`, grey | Starting, unknown, or exited | A turning arc while starting, else an empty circle |

- Every state has its own sign, so it reads without colour.
- A glyph or a fill takes the tone; words take its `-ink`, which is dark enough to read on white.
- Red is never decoration or a primary button.
- A count that waits for the owner is amber. Other counts are grey.
- A switch that is on is green.

A plugin's page never sends a colour. It names a tone (`ask`, `alarm`, `ok`, `accent`, `muted`) and the app picks the value. See [Plugin UI](/building/plugin-ui/).

### Provider marks

Each provider's mark is its owner's trademark, shown only to name the provider and drawn in its owner's colours. Never redraw one. The web client's and the iPhone app's copies match path for path, and a test checks it.

## Where an agent runs

Every row, card, chat header, and search result says it the same way, in words on one line: the provider's mark, then host, sandbox (after a box), project, branch, and manager.

```text
desk · atlas-api · rate-limit · under API release lead
```

The host is never dropped. Short of room, the line loses its end first, a whole part at a time. A host is always its name; an icon alone does not say which machine it is.

## Pictures

A chat has a picture only when the owner set one, and then it stands before the title everywhere the title does. Nothing takes its place when there is none.

## Type

- One family for every word and figure: Inter on the web, the system's font on the iPhone, where every size follows Dynamic Type.
- The code font (JetBrains Mono on the web) is for code, diffs, commands, and terminals only.
- Figures that change in place or line up in a column have digits of one width.
- Sentence case everywhere. No capitals or letter-spacing for labels.

The web scale, from `tokens.css`:

| Token | Size | Used for |
| --- | --- | --- |
| `--text-xs` | 12px | Times, counts, labels on the rail |
| `--text-sm` | 13px | Second lines, controls, section labels |
| `--text-row` | 14px | A row's title |
| `--text-body` | 15px | Reading: what an agent says |
| `--text-lg` | 17px | A screen's title |
| `--text-xl` | 22px | A phone's page title |

On a phone the small sizes step up by one, and what is typed is 16px.

## Corners, space, and rows

| Token | Value | For |
| --- | --- | --- |
| `--radius-tag` | 5px | Inline code, small tags |
| `--radius-control` | 7px | Buttons, fields, rows |
| `--radius-card` | 10px | Cards |
| `--radius-float` | 14px | The message box, menus, dialogs |

Spacing steps are `--space-3xs` (2px) through `--space-2xl` (64px): 2, 4, 8, 12, 16, 24, 40, 64. Controls are 32px tall, or 28px small; on a touch screen every target is at least 44px.

A list row has its state, or what it is, in a column at the left. Beside it, up to three lines: its title with the time at the end; what it asks or does; and where it runs, with its team, subagents, or changes at the end. A section is a small grey label with its count.

Cards are for what waits for an answer and for a board's columns. Anything else is a row or plain text on the panel; never a card in a card.

## Motion

| Token | Value |
| --- | --- |
| `--dur-micro` | 100ms |
| `--dur-short` | 150ms |
| `--dur-long` | 360ms |

A working agent's arc is the only motion that never stops. On the iPhone it holds still with Reduce Motion.

## Before you add something

- Look for a primitive that already does it: section labels, rows, the place line, state glyphs, key and value tables, and meters are all there.
- Build the same change on both apps.
- Look at it in light and dark, on a phone and on a wide window.
- If it shows state, use the glyph and its tone. If it doesn't, it has no hue.
