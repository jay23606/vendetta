#!/usr/bin/env bash
# Streamed over SSH to a remote host: moves staged .NAME.new binaries into BIN_DIR, then restarts
# UNIT when its own binary (vendetta) changed, else stops just the replaced plugins so UNIT
# restarts them (the Claude proxy stays up when only other plugins changed).
# Usage: remote_swap.sh [UNIT] [BIN_DIR]. Exits non-zero when a restart fails.
set -uo pipefail

unit="${1:-vendetta-coordinator.service}"
bin_dir="${2:-$HOME/.local/bin}"
bin_dir="${bin_dir/#\~/$HOME}"
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"

ps -u "$(id -u)" -o pid= >/dev/null || { echo "remote-swap: cannot read what runs: nothing moved"; exit 1; }
replaced=()
for f in "$bin_dir"/.*.new; do
    [ -e "$f" ] || continue
    name="${f##*/.}"
    name="${name%.new}"
    mv -f "$f" "$bin_dir/$name" || { echo "remote-swap: cannot move $name"; exit 1; }
    replaced+=("$name")
done
if [ "${#replaced[@]}" = 0 ]; then
    echo "remote-swap: nothing staged"
    exit 0
fi
echo "remote-swap: moved ${replaced[*]}"

if printf '%s\n' "${replaced[@]}" | grep -qx vendetta; then
    systemctl --user restart "$unit"; e=$?
    echo "remote-swap: restarted $unit exit $e"
    exit "$e"
fi

# A plugin's process, by its exact binary path (process names are cut to 15 characters).
plugin_pid() { ps -u "$(id -u)" -o pid=,args= | awk -v p="$bin_dir/$1" '$2 == p && NF == 2 {print $1; exit}'; }
e=0
for name in "${replaced[@]}"; do
    old=$(plugin_pid "$name")
    [ -n "$old" ] || { echo "remote-swap: $name not running"; continue; }
    kill -TERM "$old"
    new=""
    for _ in $(seq 1 30); do
        new=$(plugin_pid "$name")
        [ -n "$new" ] && [ "$new" != "$old" ] && break
        new=""
        sleep 1
    done
    echo "remote-swap: $name $old -> ${new:-none}"
    [ -n "$new" ] || e=1
done
exit "$e"
