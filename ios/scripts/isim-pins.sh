#!/bin/bash
# Pinned chats and projects in isim, on the app's own mock: the list with a pinned project and an
# exited chat pinned on top of its project, the pin mark on both; Pin from a chat's menu lifts
# the chat to the top of its project's list; the project's page shows the same order.
# Each case its own isim process. With SHOTS set, the screenshots are copied there.
# How rows sort and move is VendettaKit's PinsTests and AppModelTests' pin test.
#
# Usage: [S=<isim build>] [SHOTS=<dir>] ios/scripts/isim-pins.sh [--build]
set -uo pipefail
export ISIM_MEMORY_MAX=${ISIM_MEMORY_MAX:-6G}
. "$(dirname "$0")/isim-scenario.sh"
scenario pins "${1:-}"

has() { grep -q "id=$2\b" "$out/$1.txt"; }
menu_has() { grep -qF "id=menu-$2" "$out/$1.txt"; }
# Whether id $2 is drawn above id $3 in the dump.
above() {
  local a b
  a=$(grep -n "id=$2\b" "$out/$1.txt" | head -1 | cut -d: -f1)
  b=$(grep -n "id=$3\b" "$out/$1.txt" | head -1 | cut -d: -f1)
  [ -n "$a" ] && [ -n "$b" ] && [ "$a" -lt "$b" ]
}
# As above, for the project page drawn over the home list: the dump holds the list first and ends its
# rows at the grouping switch, so only the lines after the last one count.
above_page() {
  local from a b
  from=$(grep -n "id=home-grouping\b" "$out/$1.txt" | tail -1 | cut -d: -f1)
  a=$(tail -n +"$((from + 1))" "$out/$1.txt" | grep -n "id=$2\b" | head -1 | cut -d: -f1)
  b=$(tail -n +"$((from + 1))" "$out/$1.txt" | grep -n "id=$3\b" | head -1 | cut -d: -f1)
  [ -n "$from" ] && [ -n "$a" ] && [ -n "$b" ] && [ "$a" -lt "$b" ]
}
theme=${ISIM_DARK:+-dark}
theme=${theme:--light}

# The By project list (By state has no pins; Needs you blocks lead the tree), shop pinned and
# Docs pass (exited) pinned in vendetta.
list() {
  until_has topic-t-docs
  look list$theme; to "shot $out/list$theme.png"
  to "openurl vendetta://project/vendetta"
  until_has project-view
  until_has topic-t-docs
  look project$theme; to "shot $out/project$theme.png"
}
# Pin from the chat's menu, then the list.
pin() {
  to "openurl vendetta://project/vendetta"
  until_has project-view
  until_has topic-t-boss
  look before$theme
  to "openurl vendetta://topic/t-boss"
  until_has chat-actions
  to "tapid chat-actions"
  wait_for grep -qF "id=menu-Pin"
  look menu$theme; to "shot $out/menu$theme.png; tapid menu-Pin"
  to "openurl vendetta://project/vendetta"
  until_has project-view
  wait_for sh -c 'a=$(grep -n "id=topic-t-boss\b" "$0" | head -1 | cut -d: -f1); b=$(grep -n "id=topic-t-lead\b" "$0" | head -1 | cut -d: -f1); [ -n "$a" ] && [ -n "$b" ] && [ "$a" -lt "$b" ]'
  look pinned$theme; to "shot $out/pinned$theme.png"
}
# CASES picks some: list pin.
cases=${CASES:-list pin}
for name in $cases; do
  case $name in
    list) drive list list MUX_GROUPING=projects MUX_PINS=shop MUX_PINNED=t-docs ;;
    *) drive "$name" "$name" ;;
  esac
done
cases_done

ran() { [[ " $cases " == *" $1 "* ]]; }
ran list && check above "list$theme" topic-t-docs topic-t-starting
ran list && check above_page "project$theme" topic-t-docs topic-t-starting
ran pin && check above "before$theme" topic-t-lead topic-t-boss
ran pin && check menu_has "menu$theme" Pin
ran pin && check above "pinned$theme" topic-t-boss topic-t-lead
if [ -n "${SHOTS:-}" ]; then mkdir -p "$SHOTS" && cp "$out"/*.png "$SHOTS"/; fi
exit $failed
