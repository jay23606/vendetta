# iOS and web apps

<p align="center">
  <img src="images/ios-list.png" width="240" alt="iPhone chat list with Master, projects, and agent states">
  <img src="images/ios-chat.png" width="240" alt="iPhone chat with an agent's responses and its working bar">
  <img src="images/ios-question.png" width="240" alt="iPhone question card with a recommended option">
</p>

![The web client: a transcript of a running agent with its working line and the chat list](images/web-chat.png)

The iPhone app and the web client show the Master and each project's agents as chats:
live state, replies as they stream, questions and approvals as cards, voice notes,
photos, videos, audio files, documents, and pages, along with the
[overview](overview.md#in-the-apps), history, [schedules](scheduling.md),
[tasks](tasks.md), [changes](changes.md), managers, and models. Both talk to the
app plugin over one private WebSocket; pairing a device is in
[Connect](https://docs.vendetta.sh/start/connect/).

Elsewhere: [voice notes, Listen, voice mode, and calls](https://docs.vendetta.sh/using/voice-mode/),
[marks](https://docs.vendetta.sh/using/marks/), [Progress and usage](https://docs.vendetta.sh/using/progress/),
[keys and search](https://docs.vendetta.sh/using/search-keyboard/), and
[muting, unread, alerts, and Live Activities](notifications.md).

## Chats

The list shows the Master first, then Chats, then pinned projects, then the rest. Within a
project: pinned agents, then those its `vendetta.toml` declares, then other live agents,
then exited ones; a new agent shows at the top of its group. Rows stay put as messages
arrive and states change: only pinning, reordering, and an agent starting, exiting, being
created, or deleted move one. Pin or unpin a project or a chat from its menu; pins are the
same on every device and in the chooser. On the web, Edit pins in the More menu reorders
pinned projects. A dragged chat moves only among its group's rows: a dragged manager
moves among its peers with its team folded, and while dragging every row shows only its
picture and title. Clicking or tapping a project's header opens it and shows its rows; on
the project already open beside the list, it folds them instead (on the web, a click there
unfolds them again). Its chevron folds or unfolds it on its own, without opening it.
A project stays listed once all its chats are gone; open it to see its
history and start a New Agent there. A manager's team folds under it: tap the line
under its row, remembered on the device. The line holds its members' counts
by state, as a project's header counts its agents. A member of several managers shows beneath each.

Each chat's row has two lines: a small mark for its state, its title (medium weight, bold
while unread, with its unread count as a faint figure after the title), and the time it has
waited or since it last did something; below, what it needs or does (the question, the
command awaiting approval, its latest line), with the project's name first when the list is
by state, and at the end its changes (`+14 −2`) or its pull request (`#412`). A muted chat is dimmed. Its menu and its
chat hold the rest. A chat's top bar shows its avatar, its host at the end of its name, and
below, its state and, for a manager, its team's counts by state.

The web list groups **By state** (Needs you, Review, Working, then folded Snoozed and
Settled; muted chats are left out, except one waiting on an approval) or **By project**, the tree with teams under their managers, pins, and per-project
menus; a switch above the list picks one for this device. A project's header shows its chat count and one mark for its most urgent state. In the web client, with Settings → Projects follow the open chat on (the default), the open chat's project lists all its agents and the other projects fold to their headers; at home every project is folded, so Esc out of a chat leaves a short list of projects to move between. A folded header shows how many of its agents are running beside its other marks. A project's chevron folds or opens it by hand until you open a chat in another project or go home. A manager's chevron, under its row, folds its team and shows the members' states while folded. With the setting off, projects fold only by hand, each listing the per-project number of agents set in Settings before See all. In the web client Ctrl+K is the
one box for jumping and doing: empty, it lists what needs you, recent chats, and a few
actions; typing searches chats, projects, and messages; `>` lists only actions, which
include every screen. Ctrl+1 to 9 open the numbered chats. Row keys show while Alt is held.
The desktop sidebar's footer lists every screen, the plugins' and the app's own, each with its
status or count and its key (in the tooltip, and as a chip while Alt is held), then Settings.

On the iPhone and iPad a chat's row says where it runs in words: its harness's logo, its host,
its sandbox behind a box, its project and its branch. The host shows in full; what comes last
is cut first. A tab bar holds Inbox (with how many agents need you), Tasks, Voice, and More:
every plugin screen (Overview, Changes, Issues, Resources, Apps, Usage, …) with its figure or
what it has new, then Schedules, History and Settings. More's own number counts what those
screens have new.

Tap the title **Inbox** to group the list by state or by project, and for History, Select Agents
and Mark All as Read (it asks first). Tap a section's name to fold it, remembered on the device.
Tap **Tasks** for the list or the calendar. A project's screen has its `vendetta.toml` (the row
says when it waits for you, and opens its details with Trust or Untrust), tasks and schedules as
rows, then its agents; New Agent and its menu are at the top. Swiping a row left shows Delete,
Stop, and Pin, and **More** for the rest of the row's menu; a full swipe deletes.

**Row size** in Settings (Compact, Regular, or Large) sets how tall the list's rows are on
this device: agents, team members, and project headers. Chats keep their size.

A chat's menu holds, among others:

- **Interrupt**: ends the current turn as Escape does; the agent keeps running and your
  queued messages go on.
- **Snooze…** (in 1 hour, tonight, tomorrow morning, or a time you pick) hides the chat in
  the list's folded Snoozed section until then, and a question, an approval, an error or a new
  reply brings it back sooner; **Unsnooze** brings it back now. **Settle** moves a chat you are
  done with to the folded Settled section; **Unsettle** returns it. The web palette offers the
  same for the chat in view.
- **Notify on Team Updates** / **Quiet Team Updates** (on a manager): whether its replies to
  its team's updates alert you, over the Manager updates setting in Settings
  ([manager updates](notifications.md#manager-updates)).
- **Mark as Read**, **Mute**, **Keep**, **Make Ephemeral**: see [unread](notifications.md#unread),
  [muted agents](notifications.md#muted-agents), and
  [keeping and deleting](agents.md#keeping-and-deleting).
- **Delete**: asks right there, then stops the agent if it is idle and deletes its chat,
  history, Telegram topics, and Discord channels; its files stay. Refused for the Master, a
  kept chat, a manager whose team has members, and an agent working or asking.
- **Managers…**: add and remove its managers. **Remove from Manager** beneath a manager
  leaves that team.
- Tapping the chat's title opens a menu: the view (**Reply** shows your prompts, final replies,
  questions and approvals; **Normal** folds each run of tool calls into one line such as
  `Worked 9m · 17 tools · +14 −2`; **All** opens every call), and **Changes**, **Team** and
  **Usage**. The view is kept per device. **Changes** lists the chat's changes first when it has
  several (title and +/−), then reads the change one hunk at a
  time: switch between This turn, uncommitted work and the branch, step with the arrows or a swipe,
  long-press a line to comment, and **Send N comments** sends every comment on the change as one
  message.
- Above the composer: the agent's model, effort and context use as one line (a tap opens
  Usage), its plan as `Plan 3/5 · current step` (a tap opens it), and messages you sent while
  it works as cards with **Edit**, **Send now** and ✕ where its harness allows them.
- **Restart agent**, **Usage & Context**, **Team model & effort**, the chat's picture, and
  plugins' items such as **Changes**.

Agents link other chats, or one reply in one, as `vendetta://conversation/…`. Tapping
one opens that chat at the reply and highlights it. A chat's address in the web client,
`?conversation=HASH&reply=ANCHOR`, does the same.

## Sending

Once Vendetta accepts a message to a Claude, Codex, or omp agent, its mark under the
bubble says what the agent did with it:

- **Waiting**: the agent has not taken it yet, as while Claude holds it for its running
  turn. While a Claude or omp agent works, **Send now** stops the turn and sends what waits
  as its next turn; if the turn took the message meanwhile, it goes on with it, and if it took an earlier one, this one goes when the turn ends. A message sent while a question is open waits for the answer. While
  it can still be kept from the agent, **Cancel** takes it back.
- **Read**: it started a turn or joined the running one.
- **Not delivered**: the agent will never read it, as when Escape in Claude's terminal
  dropped it, or the agent exited first. **Resend** sends the same text as a new message,
  whenever the chat takes a prompt. Nothing is resent for you.
- **Cancelled**: you took it back.

Messages to OpenCode agents, photos, and slash commands show only how they
arrived. A mark the worker forgets in a restart goes away; it never turns into Read.

**Queue** (Ctrl+Enter on a keyboard) holds up to 50 messages for after the turn;
reorder, edit, or remove them. A prompt the agent got elsewhere, from the Master, its
terminal, or a schedule, shows in its chat too.

A message sent on a link quiet for 15 seconds checks the link first. Within about 11
seconds it is sent or reads "Offline. Not sent." with **Retry**. A message, Stop, or
Interrupt whose connection dropped before Vendetta answered goes once more on reconnect,
under the same ID, so it runs at most once; unanswered again, it reads "Not confirmed"
and Retry asks first. A message Vendetta took but lost in a restart before the agent had
it goes again by itself, with its attachments.

The composer writes rich text: bold, italic, strikethrough, code, links, quotes, lists, and
code blocks, from the Format menu or the keyboard; it goes as Markdown. A draft keeps its
text and attachments on the device until sent, across a relaunch too. Tap an attached
photo to draw on it, crop it, or turn it. `@` names an attached photo (`@Photo 2`), another
agent, or an open task. Replying to a message, an in-between response included, sends its
text as quoted context. Typing `/` suggests the commands the chat runs: its agent's own
(skills, plugins, and MCP prompts included) and Vendetta's.

Videos and files over 20 MB upload first, up to 256 MB each, with progress, × to stop, and
**Send again** to go on. On iPhone, Vendetta is in the share sheet: share photos, videos,
files (up to ten), a link, or text to the Master, a recent chat, or **New chat** in a
project.

## Questions and approvals

A question shows as a card with its options, the recommended one marked; a question with
several parts walks through them and ends on **Submit**. For your own answer, choose
**Other / custom**: the message box replies to the card.

A Claude Code or omp agent's permission dialog shows as a card naming the call: the
command or edit, the file, and why it asks, with **Allow once** and **Deny**. Allowed, the
call runs once; denied, it is refused. Other providers' approvals, a Claude subagent's, and
omp's while it has more than one open, wait in the terminal. A card that can no longer be answered loses its buttons and says
why: the agent exited, the dialog closed or changed in the terminal, or Vendetta can no
longer reach the session.

## New Agent

**New Agent** opens a full-screen composer: what you write is the agent's first message,
with photos, files, videos, or a voice note. At the top, the project (Chats by default,
or the project you came from), its place ([places](projects.md#starting-an-agent)), and
the flame that makes the chat [ephemeral](agents.md#ephemeral-chats). The chips beside
Send pick Agent or Manager, the provider, the login it runs on ("Claude · This worker",
"Codex · Coordinator", "omp's own login"), the model (those of that login), and the
effort. A provider or login the place's [placement rules](configuration.md#placement) refuse shows
grayed, and a line under the place says why ("Codex can't start here: …"); picking another
place moves off a refused one. **To Master** sends
the text to the Master's chat instead. Choosing chats and then **New Manager** opens the
manager's sheet with them as its team. **New Agent in Team** in a manager's chat menu opens
it in the manager's project: the agent, or a manager under it, starts in that team, muted,
and shows beneath the manager from the start.

The new chat opens at once with your message waiting. Until the agent takes input, a bar
says where it is: starting, waiting for the agent, a prompt to answer in its terminal, or
taking longer than usual; if it fails, why, with **Retry**. What you write meanwhile is
queued.

A running Claude or omp agent switches model or effort from **Usage & Context**: Claude
waits for a running turn to end, omp takes it only while idle.

On the web, the chat's header has a **Reply · Normal · All** switch for this device: Reply shows your
prompts, final replies, questions and approvals; Normal folds tool calls between two pieces of agent
text into one line ("Worked 9m · 17 tools · +14 −2") that opens to the calls; All shows every tool call
opened. The newest
question numbers its options: **1–9** answers, **Ctrl+Enter** answers the recommended one and goes
to the next chat that needs you. An answered question is one line, "You answered …", that opens to
the answers. Messages waiting for the agent show above the composer with Send now, Edit and ✕ or Cancel, and the
composer names the model and effort and the context used. The panel beside the chat has the tabs
**Changes**, **Plan**, **Terminal**, **Team** and **Usage**.

## Media

A video shows its first frame and length, plays in place, and opens in the viewer, which
pages through every photo and video in the chat (**Photos and Videos** in the menu):
zoom, a filmstrip to scrub, frame steps, speeds from 0.25× to 2×, Picture in Picture,
Share, and Save. A video or audio file played once is kept on the device (1 GiB, least
recently used dropped first). A copy Vendetta removed reads "No longer kept".

**Subagents** a Claude, omp, or Codex agent runs show above the composer while they work:
each one's task, type, model, current call, and how long it has run.

## Pages and pins

Pages an agent links (the `vendetta-pages` skill) open inside the chat. A page can send
the agent a message, which the chat shows with the page's title, and keeps its state in
`<page>.state.json` beside it. Pin a page you reuse: a chat keeps up to ten pinned pages
above its messages, and a page the agent rewrites stays pinned. Ready-made pages are
[apps](marketplace.md).

Agents link a page by the web link `vendetta page link FILE` prints. In a terminal it
opens the page in the web client; in the apps, in the chat. `vendetta page check FILE`
reports what would keep a page from working: a file outside the pages folder or over
1 MiB, network loads, browser storage, or a missing viewport, title, or dark colours.

**Add to Home Screen**, in a page's viewer or menu, pins a page or app. Pins are the same
on every device and listed in **Settings → Home Screen**. On the iPhone, the Vendetta
Pins widget shows them on the Home Screen or Lock Screen, with a line the app keeps (a
page's `glance` state). In the browser, each pin opens at `/?pin=<name>` and installs as
its own web app.

## Notifications

The iPhone app gets pushes once `[plugins.app.apns]` is set up
([The iPhone app](https://docs.vendetta.sh/running/iphone-app/)). A browser shows desktop
notifications while its tab is in the background, and with **Push notifications** on in
Settings, with no tab open; on an iPhone the web client must be on the Home Screen
first. Reading a chat, or answering its question, removes its notifications. While an
app is open, a message for another chat shows as a banner for 5 seconds. What alerts and
what stays quiet: [Notifications](notifications.md).

## Web client

The app port serves the web client: open `https://HOST:8743/` and pair it
([Connect](https://docs.vendetta.sh/start/connect/)). `install.sh` builds it into
`~/.local/share/vendetta/web`; `[plugins.app] web` points elsewhere. Each browser is its
own paired device. It keeps unsent attachments and voice notes, the most recently used
256 MiB of downloaded files, and played videos and audio up to 1 GiB, and asks the
browser not to evict them.

With no chat open it shows **Home**: a line for what waits on you (project files to trust,
schedules to recover), a card for each question and approval to answer in place, the chats to
review, then what runs next, what is due today, and your plan's usage; with nothing waiting it
says "All caught up".

On a touch screen it takes the iPhone app's gestures: swipe a message right to reply; a
chat right for Read, or left for Delete, Stop, Pin, and Voice Note; a history row left for
Resume, Delete, and Keep; a task right for Done or left to snooze it. Keys:
[Search and keyboard](https://docs.vendetta.sh/using/search-keyboard/).

## Connecting

Every connection needs a paired device: pairing, listing, and revoking devices are in
[Connect](https://docs.vendetta.sh/start/connect/), publishing the port in
[Publish](https://docs.vendetta.sh/running/publish/). Messages stay in the plugin's
memory; the photos, videos, and audio files chats show, your voice recordings among them,
are kept as private copies on disk, and files handed to agents in a private cache for a
day. Each device keeps its own history.
