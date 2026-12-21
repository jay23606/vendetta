# Shared by the steps that go on after a round (sourced): detaching one, running a script on another
# host over SSH or through an agent with the script's exit status as the result, and saying how it ended.

ssh_options=(-o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=30 -o ServerAliveCountMax=4)

# Runs CMD outside the round's session, with its SSH agent and the agent to alert. Fails when UNIT is
# still running.
# Usage: detach UNIT [SYSTEMD_RUN_OPTION...] -- CMD...
detach() {
    local unit="$1" options=()
    shift
    while [ "$1" != -- ]; do options+=("$1"); shift; done
    shift
    if command -v systemd-run >/dev/null 2>&1; then
        systemd-run --user --quiet --collect --unit="$unit" ${SSH_AUTH_SOCK:+--setenv=SSH_AUTH_SOCK} \
            ${DEPLOY_AGENT:+--setenv=DEPLOY_AGENT} "${options[@]}" "$@"
    else
        "$@" &
    fi
}

# Sounds an alert in the chat of the agent that ran the round, if one did.
# Usage: alert_agent TEXT
alert_agent() {
    [ -n "${DEPLOY_AGENT:-}" ] || return 0
    VENDETTA_AGENT="$DEPLOY_AGENT" timeout 30 vendetta alert --sound alarm "${1:0:300}" >/dev/null 2>&1 || true
}

# A step's EXIT trap: its log ends with `NAME-done $result`, and a failure alerts the round's agent.
# Usage: trap 'ended NAME WHAT LOG' EXIT
ended() {
    local why
    echo "end $(date +%T)"
    echo "$1-done $result"
    [ "$result" != 0 ] || return 0
    why=$(grep '^FAIL' "$3" 2>/dev/null | tail -1 | cut -c1-140 || true)
    alert_agent "$2 failed: ${why:-no reason given}. Log: $3"
}

# Prints the script on stdin as one that holds WORKTREE's lock while it runs, so two rounds never
# share the worktree, reads no input (over SSH its input is its own text), and ends its output with
# `script-exit STATUS`. The shell that runs the commands holds the lock on fd 9: one that can leave a
# daemon behind needs `9>&-`, on itself or a `( )`: around `{ }` macOS's bash 3.2 still hands it on. Status 9 means the lock was taken and nothing was done.
# Usage: locked_script WORKTREE < SCRIPT
locked_script() {
    cat <<EOF
(
set -u
export PATH=\$HOME/.cargo/bin:\$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:\$PATH
mkdir -p "$(dirname "$1")" && exec 9>"$1.lock" || exit 8
python3 -c 'import fcntl, sys
try: fcntl.flock(9, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError: sys.exit("another deploy is using $1: nothing done")' || exit 9
$(cat)
) </dev/null
status=\$?
echo "script-exit \$status"
exit \$status
EOF
}

# Says what a script's failure on HOST means, and returns its status.
script_ended() {
    case "$2" in
        0) ;;
        124) echo "FAIL [remote]: no exit status after 90 min: the script may still be running on $1" ;;
        255) echo "FAIL [remote]: no connection to $1, or it was lost: the script may still be running there" ;;
        *) echo "FAIL [remote]: the script on $1 ended with exit $2" ;;
    esac
    return "$2"
}

# Runs SCRIPT in `bash -s` on HOST (its login shell does not matter), its output in LOG, and returns its
# exit status. A lost connection is noticed within about two minutes.
# Usage: over_ssh HOST SCRIPT LOG
over_ssh() {
    local status=0
    timeout 5400 ssh "${ssh_options[@]}" "$1" bash -s < "$2" > "$3" 2>&1 || status=$?
    tail -25 "$3"
    script_ended "$1" "$status"
}

# Waits for agent KEY, running a locked_script on HOST, to reply with its `script-exit` line, and returns
# that status; or 0 once ARRIVED, the script's own last act, is there. The agent is deleted only then:
# before, that could end the script.
# Usage: over_agent HOST KEY [ARRIVED]
over_agent() {
    local status="" reply=""
    for _ in $(seq 1 540); do
        sleep 10
        reply=$(vendetta agent transcript "$2" --limit 3 2>/dev/null | python3 -c '
import json, sys
print("\n".join(m.get("text") or "" for m in json.load(sys.stdin)["messages"] if not m.get("owner")))' 2>/dev/null) || true
        status=$(grep -oE 'script-exit [0-9]+' <<<"$reply" | tail -1 | cut -d' ' -f2) || true
        [ -z "${3:-}" ] || [ ! -s "$3" ] || status=0
        [ -z "$status" ] || break
    done
    tail -25 <<<"$reply"
    if [ -n "$status" ]; then
        vendetta agent delete "$2" >/dev/null 2>&1 && echo "agent deleted" || echo "agent left to auto-delete"
    fi
    script_ended "$1" "${status:-124}"
}
