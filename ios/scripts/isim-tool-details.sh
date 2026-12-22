#!/bin/bash
# Expandable tool calls in isim, on the app's own mock (-UITestScenario paired, MUX_TOOL_DETAILS and MUX_LIVE_DIFFS): Run's
# working turn shows its tool lines and edit cards in the order the agent made them; a Bash call opens to its input,
# output and status; a failed call and a call the worker can no longer read open to theirs; with Show Tool Calls
# turned off in Settings the tool lines are gone. What reaches the server is VendettaTests'
# (ToolDetailsTests). With SHOTS set, the screenshots are copied there.
#
# Usage: [S=<folder of an isim build, target/ios-linux>] [SHOTS=<dir>] ios/scripts/isim-tool-details.sh [--build]
set -uo pipefail
export ISIM_MEMORY_MAX=${ISIM_MEMORY_MAX:-6G}
. "$(dirname "$0")/isim-scenario.sh"
scenario tool-details "${1:-}"

has() { grep -q "id=$2\b" "$out/$1.txt"; }
says() { grep -q "text=.*$2" "$out/$1.txt"; }
# No text of the screen holds a tool line's key or the marks around it.
keyless() { [ -s "$out/$1.txt" ] && ! grep -Eq "text=.*($(printf '\uFDD1')|k(r0|c1|r1|g1|u1|a1|b2)\b)" "$out/$1.txt"; }

chat=vendetta://topic/t-running

export ISIM_TIMEOUT=${ISIM_TIMEOUT:-480}
# In Normal two or more calls in a row fold into a run line: a tap on it opens the calls.
run parts "wait 8; openurl $chat; wait 10; dump views $out/folded.txt; taptext Worked · 2 tools; wait 4; taptext Working · 5 tools · +63 −2; wait 4; dump views $out/parts.txt; shot $out/parts.png; tapid tool-line-kc1; wait 10; dump views $out/bash.txt; shot $out/bash.png; tapid tool-line-kc1; wait 8; dump views $out/closed.txt; quit" MUX_TOOL_DETAILS=1 MUX_LIVE_DIFFS=1
run failed "wait 8; openurl $chat; wait 10; taptext Working · 5 tools · +63 −2; wait 4; tapid tool-line-kg1; wait 25; dump views $out/failed.txt; shot $out/failed.png; wait 30; shot $out/failed-later.png; quit" MUX_TOOL_DETAILS=1 MUX_LIVE_DIFFS=1
run unavailable "wait 8; openurl $chat; wait 10; taptext Working · 5 tools · +63 −2; wait 4; tapid tool-line-ku1; wait 25; dump views $out/unavailable.txt; shot $out/unavailable.png; quit" MUX_TOOL_DETAILS=1 MUX_LIVE_DIFFS=1
run off "wait 8; openurl vendetta://settings; wait 6; tapid show-tool-calls; wait 3; dump views $out/settings.txt; openurl $chat; wait 10; dump views $out/off.txt; shot $out/off.png; quit" MUX_TOOL_DETAILS=1 MUX_LIVE_DIFFS=1
cases_done

for screen in folded parts bash closed failed unavailable off; do check keyless $screen; done
check not has folded tool-line-kc1
check says folded "Worked · 2 tools"
check has parts tool-line-kc1
check has parts tool-line-kg1
check says parts "src/scheduler/attempt.rs"
check not has parts tool-detail
check has bash tool-detail
check says bash "cargo test -p scheduler -- --test-threads 1"
check says bash "running 12 tests"
check says bash "Earlier output is not shown"
check has bash tool-detail-status-ok
check not has closed tool-detail
check has failed tool-detail-status-failed
check says failed "Permission denied"
check says failed "The rest of the input is not shown"
check has unavailable tool-detail-unavailable
check says unavailable "Details unavailable"
check has unavailable tool-line-ku1
check has settings show-tool-calls
check not has off tool-line-kc1
check not has off tool-line-kr1

if [ -n "${SHOTS:-}" ]; then
  mkdir -p "$SHOTS"
  cp "$out"/*.png "$SHOTS"/
fi
[ "$failed" = 0 ] && echo "isim tool details: all passed" || echo "isim tool details: failures above"
exit "$failed"
