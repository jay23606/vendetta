#!/bin/bash
# Placement rules and the Login row in isim on the app's own mock (UITestScenario's launch
# options: on gpu-box, shop's default place, Codex is refused and omp may not use this
# worker's Claude login). new-chat: shop's new chat says what gpu-box
# refuses, a refused harness takes no pick, OMP preselects the place's login, the refused login
# shows in the Login menu, and Codex on the coordinator lists only its models. place: picking This
# computer drops the refusals and lets Codex be picked, whose one login needs no Login menu.
# manager: the manager's sheet from a chosen shop chat shows the same lines and Login menu.
# One isim process per case, two at a time, driven from here and waiting on the screen. With SHOTS
# set, the cases' screenshots are copied there.
#
# Usage: [S=<folder of an isim build, target/ios-linux>] [SHOTS=<dir>] [CASES="new-chat place manager"] ios/scripts/isim-placement.sh [--build]
set -uo pipefail
. "$(dirname "$0")/isim-scenario.sh"
scenario placement "${1:-}"

has() { grep -q "id=$2\b" "$out/$1.txt"; }
says() { grep -qF "$2" "$out/$1.txt"; }
# The view whose id is $1 says $2, in the dump $3.
view_says() {
  awk -v id="id=$1" '{ match($0, /^ */) } on && RLENGTH <= depth { exit } on; $NF == id { on = 1; depth = RLENGTH }' "$3" |
    grep -qxE " *UILabel .* text=$2"
}
# shop's new chat, once the projects are read: a chat opened before them shows none, so it closes and opens again.
open_shop() {
  local try
  for try in 1 2 3; do
    until_has project-new-shop; to "tapid project-new-shop"
    VENDETTA_TEST_ISIM_WAIT_MS=45000 until_has new-chat-place && return 0
    to "tapid new-chat-cancel"
  done
  return 1
}
codex_line_gone() { ! grep -qF "Codex can't start here" "$1"; }

new_chat() {
  open_shop
  until_has new-chat-login
  look shop; to "shot $out/new-chat-shop.png; tapid new-chat-provider"
  until_has "menu-Codex"
  look harness; to "shot $out/harness-menu.png; tapid menu-Codex"
  wait_for grep -q "id=new-chat-placement\b"
  look harness-kept; to "shot $out/harness-kept.png"
  # A refused item's tap may leave the menu open.
  has harness-kept menu-OMP || to "tapid new-chat-provider"
  until_has "menu-OMP"; to "tapid menu-OMP"
  until_says "only from the coordinator"
  look omp; to "shot $out/omp-login-chip.png; tapid new-chat-login"
  until_has "menu-Codex on the coordinator"
  look login; to "shot $out/login-row.png; tapid menu-Codex on the coordinator"
  until_says "Codex on the coordinator"
  to "tapid new-chat-model"
  until_has "menu-GPT-5.5"
  look models; to "shot $out/models-on-chatgpt.png"
}
place() {
  open_shop
  until_says "Codex can't start here"
  look gpu; to "shot $out/place-gpu.png; tapid new-chat-place"
  until_has new-chat-place-host
  to "tapid new-chat-place-host"
  wait_for codex_line_gone
  look host; to "shot $out/place-host.png; tapid new-chat-provider"
  until_has "menu-Codex"; to "tapid menu-Codex"
  wait_for view_says new-chat-provider Codex
  look codex; to "shot $out/place-host-codex.png"
}
manager() {
  until_has home-grouping; to "tapid home-grouping"
  until_has "menu-Select agents"; to "tapid menu-Select agents"
  until_has topic-t-store; to "tapid topic-t-store"
  until_has selection-new-manager; to "tapid selection-new-manager"
  until_has new-agent-login
  look sheet; to "shot $out/manager-sheet.png; tapid new-agent-provider"
  until_has "menu-OMP"; to "tapid menu-OMP"
  until_says "only from the coordinator"
  to "tapid new-agent-login"
  until_has "menu-Codex on the coordinator"
  look manager-login; to "shot $out/manager-login.png"
}
want() { [ -z "${CASES:-}" ] || [[ " $CASES " == *" $1 "* ]]; }

# Two at a time: four isim processes at once leave the mock's project list too slow to arrive.
want new-chat && drive new-chat new_chat ISIM_SOFTWARE_KEYBOARD=0 MUX_GROUPING=projects
cases_done
want place && drive place place ISIM_SOFTWARE_KEYBOARD=0 MUX_GROUPING=projects
want manager && drive manager manager ISIM_SOFTWARE_KEYBOARD=0 MUX_GROUPING=projects
cases_done

if want new-chat; then
  check says shop "Codex can't start here: Codex stays off the GPU box"
  check says harness-kept "Claude"
  check says omp "Claude on the coordinator"
  check says login "Claude on "
  check has models "menu-GPT-5.5"
  check not has models "menu-Opus 5.5"
fi
if want place; then
  check says gpu "Codex can't start here"
  check not says host "Codex can't start here"
  check view_says new-chat-place "This computer" "$out/codex.txt"
  check view_says new-chat-provider Codex "$out/codex.txt"
  check not has codex new-chat-login
fi
if want manager; then
  check says sheet "Codex can't start here"
  check says manager-login "Claude on the coordinator"
fi

[ -n "${SHOTS:-}" ] && mkdir -p "$SHOTS" && cp "$out"/*.png "$SHOTS"/
exit $failed
