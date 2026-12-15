#!/usr/bin/env bash
# Streamed over SSH to a remote coordinator/proxy host: checks whether any proxied
# Claude upstream connection moved bytes over a 2-second window.
# Prints "<active_flag> <open_conns>" where active_flag=0 means quiet.
set -euo pipefail

sample_bytes() {
    local pids
    pids=$(pgrep -u "$(id -u)" -x vendetta-claude-proxy 2>/dev/null || true)
    if [ -z "$pids" ]; then
        echo "0:"
        return 0
    fi
    ss -tnpi 2>/dev/null | awk -v pids="$pids" '
        BEGIN { split(pids, p, /\n/); for (i in p) want["pid=" p[i] ","] = 1; n = 0; sum = 0 }
        /^ESTAB/ {
            keep = 0
            for (k in want) if (index($0, k) > 0) keep = 1
            if (keep) n++
            next
        }
        keep {
            if (match($0, /bytes_acked:([0-9]+)/, a)) sum += a[1]
            if (match($0, /bytes_received:([0-9]+)/, r)) sum += r[1]
            keep = 0
        }
        END { printf "%d:%d\n", n, sum }
    '
}

s1=$(sample_bytes)
n1=${s1%%:*}
b1=${s1#*:}
if [ "$n1" = 0 ]; then
    echo "0 0"
    exit 0
fi

sleep 2
s2=$(sample_bytes)
n2=${s2%%:*}
b2=${s2#*:}
if [ "$b1" = "$b2" ]; then
    echo "0 $n2"
else
    echo "1 $n2"
fi
