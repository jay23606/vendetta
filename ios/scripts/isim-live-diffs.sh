#!/bin/bash
# Live diffs in isim, on the app's own mock (-UITestScenario paired, MUX_LIVE_DIFFS): Run's working turn shows its two
# edits as cards (path, +N −M, the second pending), a card opens to its diff lines and closes again, and with Show Live
# Diffs turned off in Settings the cards are gone and the tool lines are back. What reaches the server is VendettaTests'
# (testTheSettingIsOnByDefaultPersistsAndIsSentToTheServer). With SHOTS set, the screenshots are copied there.
#
# Usage: [S=<folder of an isim build, target/ios-linux>] [SHOTS=<dir>] ios/scripts/isim-live-diffs.sh [--build]
set -uo pipefail
export ISIM_MEMORY_MAX=${ISIM_MEMORY_MAX:-6G}
. "$(dirname "$0")/isim-scenario.sh"
scenario live-diffs "${1:-}"

has() { grep -q "id=$2\b" "$out/$1.txt"; }
says() { grep -q "text=.*$2" "$out/$1.txt"; }

chat=vendetta://topic/t-running

export ISIM_TIMEOUT=${ISIM_TIMEOUT:-480}
run on "wait 8; openurl $chat; wait 10; dump views $out/on.txt; shot $out/on.png; taptext src/scheduler/attempt.rs; wait 3; dump views $out/open.txt; shot $out/open.png; taptext src/scheduler/attempt.rs; wait 3; dump views $out/closed.txt; shot $out/closed.png; quit" MUX_LIVE_DIFFS=1
run off "wait 8; openurl vendetta://settings; wait 6; tapid show-live-diffs; wait 3; dump views $out/settings.txt; shot $out/settings.png; openurl $chat; wait 10; taptext Working · 3 tools; wait 4; dump views $out/off.txt; shot $out/off.png; quit" MUX_LIVE_DIFFS=1
cases_done

check has on live-edit-card-lease.rs
check says on "src/scheduler/attempt.rs"
check says on "src/scheduler/lease.rs"
check says on "Uncommitted changes"
check says on "Pending"
check not says on "Edit(src/scheduler/attempt.rs)"
check says open "fn retry"
check says open "let result = attempt"
check not says closed "let result = attempt"
check has settings show-live-diffs
check not has off live-edit-card-lease.rs
check says off "Edit(src/scheduler/attempt.rs)"

if [ -n "${SHOTS:-}" ]; then
  mkdir -p "$SHOTS"
  cp "$out"/*.png "$SHOTS"/
fi
[ "$failed" = 0 ] && echo "isim live diffs: all passed" || echo "isim live diffs: failures above"
exit "$failed"
