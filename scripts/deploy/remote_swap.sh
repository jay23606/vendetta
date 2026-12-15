#!/usr/bin/env bash
# Streamed over SSH to a remote host: atomically swaps staged .NAME.new binaries in
# BIN_DIR and restarts UNIT (if the main binary changed) or signals replaced plugins.
# Usage: remote_swap.sh [UNIT] [BIN_DIR]
set -euo pipefail

unit="${1:-vendetta-coordinator.service}"
bin_dir="${2:-$HOME/.local/bin}"
bin_dir="${bin_dir/#\~/$HOME}"

restart_unit=0
replaced=()
for f in "$bin_dir"/.*.new; do
    [ -e "$f" ] || continue
    name="${f##*/.}"
    name="${name%.new}"
    mv -f "$f" "$bin_dir/$name"
    replaced+=("$name")
    if [ "$name" = "vendetta" ]; then
        restart_unit=1
    fi
done

if [ "${#replaced[@]}" = 0 ]; then
    echo "remote-swap: nothing staged"
    exit 0
fi

export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
if [ "$restart_unit" = 1 ] && [ -n "$unit" ]; then
    systemctl --user restart "$unit"
    echo "remote-swap: restarted $unit (${replaced[*]})"
else
    for name in "${replaced[@]}"; do
        for pid in $(pgrep -u "$(id -u)" -x "$name" 2>/dev/null || true); do
            exe=$(readlink "/proc/$pid/exe" 2>/dev/null || true)
            if [[ "$exe" == "$bin_dir/$name"* ]]; then
                kill -TERM "$pid" 2>/dev/null || true
            fi
        done
    done
    echo "remote-swap: signaled (${replaced[*]})"
fi
