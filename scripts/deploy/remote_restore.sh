#!/usr/bin/env bash
# Streamed over SSH to a remote host: puts back the binaries and unit file round TAG staged there, then
# restarts UNIT. Its last line says how it went, or which step failed.
# Usage: remote_restore.sh TAG BIN_DIR UNIT
set -uo pipefail

staged="$HOME/.cache/vendetta-deploy/rollback-$1"
bin_dir="${2/#\~/$HOME}"
unit="$3"
units="$HOME/.config/systemd/user"
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"

fail() { echo "failed: $1"; exit 1; }

[ -d "$staged" ] || { echo "nothing staged by round $1"; exit 0; }
for file in "$staged"/*; do
    [ -e "$file" ] || continue
    name="${file##*/}"
    case "$name" in
        *.service) cp -f "$file" "$units/$name" && systemctl --user daemon-reload || fail "restoring the unit $name" ;;
        *) cp -f "$file" "$bin_dir/.$name.rb" && mv -f "$bin_dir/.$name.rb" "$bin_dir/$name" || fail "restoring $name" ;;
    esac
done
systemctl --user restart "$unit" || fail "restarting $unit"
echo restored
