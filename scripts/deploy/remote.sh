# Shared by agent_after.sh and tf_after.sh (sourced): a step detached from the round, and a script
# run on another host over SSH, whose exit status is the step's.

# Runs CMD outside the round's session, with this one's SSH agent. Fails when UNIT is still running.
# Usage: detach UNIT [SYSTEMD_RUN_OPTION...] -- CMD...
detach() {
    local unit="$1" options=()
    shift
    while [ "$1" != -- ]; do options+=("$1"); shift; done
    shift
    if command -v systemd-run >/dev/null 2>&1; then
        systemd-run --user --quiet --collect --unit="$unit" ${SSH_AUTH_SOCK:+--setenv=SSH_AUTH_SOCK} \
            "${options[@]}" "$@"
    else
        "$@" &
    fi
}

# Prints the script on stdin as one that holds WORKTREE's lock while it runs, so two rounds never
# share the worktree, and that reads no input: over SSH its input is its own text. The lock stays
# with the outer shell, since a build can leave a daemon behind that would keep it. Exits 9 when
# the lock is taken.
# Usage: locked_script WORKTREE < SCRIPT
locked_script() {
    cat <<EOF
set -u
export PATH=\$HOME/.cargo/bin:\$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:\$PATH
mkdir -p "$(dirname "$1")" && exec 9>"$1.lock" || exit 8
python3 -c 'import fcntl, sys
try: fcntl.flock(9, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError: sys.exit("another deploy is using $1: nothing done")' || exit 9
(
exec 9>&-
$(cat)
) </dev/null
EOF
}

# Runs SCRIPT in `bash -s` on HOST (its login shell does not matter), its output in LOG, and returns its
# exit status, saying what a failure means. A lost connection is noticed within about two minutes.
# Usage: over_ssh HOST SCRIPT LOG
over_ssh() {
    local status=0
    timeout 5400 ssh -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=30 -o ServerAliveCountMax=4 \
        "$1" bash -s < "$2" > "$3" 2>&1 || status=$?
    case "$status" in
        0) ;;
        124) echo "FAIL [ssh]: no end after 90 min: the script may still be running on $1" ;;
        255) echo "FAIL [ssh]: no connection to $1, or it was lost: the script may still be running there" ;;
        *) echo "FAIL [ssh]: the script on $1 ended with exit $status" ;;
    esac
    return "$status"
}
