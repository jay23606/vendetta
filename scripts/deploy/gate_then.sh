#!/usr/bin/env bash
# Runs CMD once every configured active_check reports quiet (leading token "0"),
# bounded by QUIET_WAIT_SECS (default 900).
# Usage: gate_then.sh QUIET_WAIT_SECS CHECK_CMD_OR_EMPTY -- CMD...
set -euo pipefail

wait_secs="${1:?}"
check_cmd="${2:-}"
shift 2
[ "${1:-}" = "--" ] && shift

if [ -n "$check_cmd" ]; then
    t0=$(date +%s)
    while true; do
        r=$(eval "$check_cmd") || { echo "FAIL [gate_then]: active check failed: $check_cmd" >&2; exit 1; }
        first=${r%% *}
        [ "$first" = "0" ] && break
        if [ $(( $(date +%s) - t0 )) -gt "$wait_secs" ]; then
            echo "TIMEOUT [gate_then]: no quiet window in ${wait_secs}s ($r)" >&2
            exit 2
        fi
        sleep 1
    done
    echo "$(date -u +%H:%M:%S) quiet window ($r): running $*"
fi

"$@"
