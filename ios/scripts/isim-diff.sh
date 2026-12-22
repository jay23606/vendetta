#!/bin/bash
# The diff plugin's pages in isim, on the app's own mock (-UITestScenario paired):
# the Changes list opens; deleted chats' open changes are listed and closed; Branch vs main, Commits, and Uncommitted each show, and
# the tabs move between them; a commit opens from Commits; a lazy
# lockfile loads its hunks by patch; a line and a file marked and sent reach the
# chat with their page marks; a thread shows under its line. One isim process per
# case, all at once, each capped at 8 GB, driven from here and waiting on the screen. With SHOTS set, the cases' screenshots are copied there.
#
# Usage: [S=<folder of an isim build, target/ios-linux>] [SHOTS=<dir>] ios/scripts/isim-diff.sh [--build]
# Needs isim and ~/.local/share/vendetta-ios/tools (docs/dev/apps.md); --build
# first builds this checkout's app there, incrementally (isim-build.sh).
set -uo pipefail
. "$(dirname "$0")/isim-scenario.sh"
scenario diff "${1:-}"

has() { grep -q "id=$2\b" "$out/$1.txt"; }
says() { grep -q "text=.*$2" "$out/$1.txt"; }
# A label's later lines: the listing gives each its own.
goes_on() { grep -q "^[^=]*$2" "$out/$1.txt"; }

change=vendetta://page/diff/change-c7f3a
# Nothing is touched by its place on the screen: a control by its identifier, the first row by
# its title, as isim gives the first control the page's identifier.
# Each step waits for what it needs on the screen, as isim's frames and the in-app mock
# share the main thread and take longer the busier the host is.
open() { until_says Master; to "openurl $1"; until_has "$2"; }
list() {
  open vendetta://page/diff/changes ui-row-row:b21e0
  look list; to "shot $out/list.png; taptext Backoff for the link"
  until_has plugin-page-diff-change-c7f3a
  look list-open
}
deleted() {
  open vendetta://page/diff/changes ui-button-deleted-list
  look deleted; to "tapid ui-button-deleted-list"
  until_has ui-button-close:2
  look deleted-listed; to "shot $out/deleted-listed.png; tapid ui-button-close:2"
  until_says "Close the 1 with no branch"
  look deleted-ask; to "shot $out/deleted-ask.png; taptext Close the 1 with no branch"
  until_has ui-button-close:1
  look deleted-closed; to "shot $out/deleted-closed.png"
}
picker() {
  open $change ui-picker
  until_says "Revision 3 · latest"
  look picker; to "tapid ui-picker"
  until_has ui-picker-sheet
  until_says "Revision 1"
  look picker-open; to "shot $out/picker-open.png; tapid ui-pick-1"
  until_says "r3 is newer"
  look picker-r2; to "shot $out/picker-r2.png"
}
branch() {
  open $change diff-thread-t:1
  look branch; to "shot $out/branch.png; tapid ui-segment-3"
  until_has ui-row-commit:8e1d4c0b7a6f
  look commits; to "shot $out/commits.png; tapid ui-row-commit:3b9c2f71a0d4"
  until_has plugin-page-diff-commit-c7f3a-3b9c2f71a0d4
  until_says crates/link/src
  look commit; to "shot $out/commit.png"
}
work() {
  open $change ui-segment-1
  to "tapid ui-segment-1"
  until_says "Not committed yet"
  until_has diff-file-f:0
  look work; to "shot $out/work.png"
}
lazy() {
  open $change diff-file-f:3
  to "tapid diff-file-f:0; wait 1; tapid diff-file-f:1; wait 1; tapid diff-file-f:2; wait 1"
  look lazy-closed; to "tapid diff-file-f:3"
  until_has diff-line-h:3:0-0
  wait_for not grep -q 'id=diff-loading-f:3\b'
  look lazy; to "shot $out/lazy.png"
}
marks() {
  open $change diff-line-h:0:0-4
  # One line: isim's keyboard covers the others (a range is the UI tests').
  to "tapid diff-line-h:0:0-4"
  until_has page-note
  to "type Read this from the config"
  until_says "Read this from the config"
  look drafting; to "shot $out/drafting.png; key return; wait 1; tapid diff-comment-f:0; wait 1; type Split this file; key return"
  until_says "Send 2 marks"
  look drafted; to "shot $out/drafted.png; tapid page-marks-send"
  until_has page-mark-note-2
  wait_for not grep -q 'id=delivery-sending\b'
  look sent; to "shot $out/sent.png"
}
# Every case at once, each its own isim process with its own device data; then the checks.
for name in list picker branch work lazy marks; do drive $name $name; done
drive deleted deleted MUX_DELETED_CHATS=1
cases_done

check has list plugin-page-diff-changes
check has list ui-row-row:b21e0
check says list "Backoff for the link"
check has list-open plugin-page-diff-change-c7f3a
# A change's row reads its title over one line of project, branch, state, counts, and age.
check says list "link-backoff"
check not has list ui-row-rev:3

# Two open changes of deleted chats: a button lists them alone, with the one that closes them,
# which asks first; those with no branch closed, the other is still listed and still open.
check says deleted "2 from deleted chats"
check has deleted ui-row-row:b21e0
check not has deleted ui-button-close:2
check not has deleted-listed ui-row-open-row:b21e0
check has deleted-listed ui-row-open-row:d1
check says deleted-ask "Branch gone: 1 change"
check goes_on deleted-ask "can't be opened again"
check says deleted-ask "Close all 2"
check not has deleted-closed ui-row-open-row:d1
check has deleted-closed ui-row-open-row:d2
check says deleted-closed "1 from deleted chats"

# The revision picker: the latest shows; its sheet lists every revision, and one picked opens in place.
check says picker "Revision 3 · latest"
check has picker-open ui-picker-sheet
check says picker-open "Revision 2"
check says picker-open "Revision 1"
check has picker-r2 plugin-page-diff-change-c7f3a-r2
check says picker-r2 "r3 is newer"

# This turn, Uncommitted, Branch, Commits; isim names the first of them for the page.
check says branch "This turn 1"
for view in 1 2 3; do check has branch ui-segment-$view; done
check has branch diff-file-f:0
check has branch diff-line-h:0:0-0
# The headerless part goes on from the hunk before it: its first line is old 52, new 55 (the
# iPad nests the line deeper than the phone).
continues() { grep -A30 'id=diff-line-h:0:1-0$' "$out/branch.txt" | grep -q 'text=55$'; }
check continues
check has branch diff-thread-t:0
check has branch diff-thread-t:1
check has commits plugin-page-diff-commits-c7f3a
check has commits ui-row-commit:8e1d4c0b7a6f
check has commit plugin-page-diff-commit-c7f3a-3b9c2f71a0d4
# Its one file; isim names the page's first control for the page, here the file's header.
check says commit "link.rs"
check says commit "crates/link/src"
check not has commit diff-file-f:1
# A commit is its own screen over Commits: the navigation's back, no button back.
check not says commit "Back to commits"

check has work plugin-page-diff-work-c7f3a
check says work "Not committed yet"
check has work diff-file-f:0

# The lockfile starts closed and lazy: opened, it loads, and its hunks arrive by patch.
check says lazy-closed "lockfile"
check not has lazy-closed diff-line-h:3:0-0
check has lazy diff-line-h:3:0-0
check not has lazy diff-loading-f:3

# A line of a hunk and the whole file, sent: the chat opens once the mock takes them and shows
# them, confirmed. isim redraws every ancestor of a view whose observed property changes, so with
# the chat over the diff page each chat event redraws the hidden page too (about 10 s each), and
# the in-app mock answers on the main actor: a chat opened before the send is taken misses the
# send's 30 s confirmation in isim, not on a phone.
check has drafting page-note
check says drafting "new 42"
check has drafted page-marks-tray
check says drafted "Send 2 marks"
check has sent page-mark-note-1
check has sent page-mark-note-2
# The line went as its place in its hunk: the mock words it from the labels it holds.
check says sent "link.rs · new 42"
check says sent "Split this file"
check not has sent delivery-sending

if [ -n "${SHOTS:-}" ]; then
  mkdir -p "$SHOTS"
  cp "$out/list.png" "$SHOTS/changes-list.png"
  cp "$out/branch.png" "$SHOTS/branch-vs-main.png"
  cp "$out/commits.png" "$SHOTS/commits.png"
  cp "$out/work.png" "$SHOTS/uncommitted.png"
  cp "$out/drafting.png" "$SHOTS/line-selected-draft.png"
  cp "$out/sent.png" "$SHOTS/chat-page-marks.png"
fi

[ $failed = 0 ] && echo "isim diff passed" || echo "isim diff FAILED"
exit $failed
