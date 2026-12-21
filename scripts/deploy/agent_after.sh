#!/usr/bin/env bash
# Updates a remote host: over SSH when the host sets `ssh` (the script runs in `bash -s`, so the
# login shell does not matter), else by creating an ephemeral Vendetta agent on --place.
# `start` mode runs in the foreground (create_agent requires a terminal); it detaches `ssh` mode, which
# runs the script, or `poll` mode, which waits for the agent's reply. The log ends with `agent-done STATUS`.
# Usage: agent_after.sh COMMIT TAG STATE_DIR HOST_JSON start|ssh|poll [AGENT_KEY]
set -euo pipefail
# Absolute, so the detached poller finds this script from any working directory.
self="$(readlink -f "$0")"
. "$(dirname "$self")/remote.sh"

commit="${1:?}"
tag="${2:?}"
state_dir="${3:?}"
host_json="${4:?}"
mode="${5:-start}"
key="${6:-}"

log_dir="$state_dir/logs"
mkdir -p "$log_dir"
short="${commit:0:12}"

# Fields name paths on the remote host: never expanded here.
read_field() {
    python3 -c 'import json,sys; d=json.loads(sys.argv[1]); print(d.get(sys.argv[2],""))' "$host_json" "$1"
}

place=$(read_field place)
provider=$(read_field provider); provider=${provider:-omp}
login=$(read_field login); login=${login:-claude}
cwd=$(read_field cwd)
worktree="$(dirname "$cwd")/$(basename "$cwd")-wt/deploy-agent"
worker_id=$(read_field worker_id)
coord_ssh=$(read_field coordinator_ssh)
host_ssh=$(read_field ssh)
run="$log_dir/agent-$place-$tag"
# A file per run that began here and is not known to have ended well: a worker on the commit is not a
# whole install.
unfinished="$state_dir/unfinished-$place"
launchd_csv=$(python3 -c 'import json,sys; print(",".join(json.loads(sys.argv[1]).get("launchd_labels", [])))' "$host_json")

installed() {
    local out
    if [ -n "$coord_ssh" ]; then
        out=$(ssh "${ssh_options[@]}" "$coord_ssh" 'XDG_RUNTIME_DIR=/run/user/$(id -u) ~/.local/bin/vendetta coordinator workers --json')
    else
        out=$(vendetta coordinator workers --json)
    fi
    python3 -c '
import json, sys
d = json.loads(sys.argv[1])
workers = d["workers"] if isinstance(d, dict) else d
wid = sys.argv[2]
print(next(("%s %s" % (w["state"], w.get("revision") or "-") for w in workers if w.get("id") == wid), "absent -"))
' "$out" "$worker_id"
}

# The update, as run on the host.
update_script() {
    local launchd_check=""
    if [ -n "$launchd_csv" ]; then
        launchd_check="for n in ${launchd_csv//,/ }; do launchctl print gui/\$(id -u)/\$n >/dev/null 2>&1 || { echo \"\$n is not loaded\"; exit 15; }; done"
    fi
    locked_script "$worktree" <<EOF
# On a Mac install.sh writes its PATH into the workers' launchd jobs: theirs goes first and stays.
P=\$(plutil -extract EnvironmentVariables.PATH raw -o - "\$HOME/Library/LaunchAgents/dev.vendetta.notify.plist" 2>/dev/null) || P=
PATH=\$(printf %s "\$P:\$PATH" | awk -v RS=: -v ORS=: '\$0 != "" && !seen[\$0]++')
export PATH=\${PATH%:}
C=$commit
W=$worktree
REPO=$cwd
LOG="\${XDG_STATE_HOME:-\$HOME/.local/state}/vendetta/host-deploy.log"
mkdir -p "\$(dirname "\$LOG")"
git -C "\$REPO" fetch -q origin main 9>&- || exit 10
[ -d "\$W" ] || git -C "\$REPO" worktree add -q --detach "\$W" \$C || exit 11
git -C "\$W" checkout -q --detach \$C || exit 12
down=0
for i in \$(seq 1 720); do
  busy=\$(vendetta agent list 2>/dev/null | python3 -c 'import json,sys
d=json.load(sys.stdin); d=d["agents"] if isinstance(d,dict) else d
print(sum(1 for a in d if not a.get("worker") and a.get("state")=="running" and "Host update" not in (a.get("title") or "") and "TestFlight" not in (a.get("title") or "")))' 2>/dev/null)
  [ "\$busy" = 0 ] && break
  # A worker that has not answered for a minute is down: a restart interrupts nothing.
  [ -n "\$busy" ] && down=0 || down=\$((down + 1))
  [ "\$down" = 12 ] && { echo "the worker does not answer: installing"; busy=0; break; }
  sleep 5
done
[ "\$busy" = 0 ] || { echo "agents still mid-turn after 60 min: not installed"; exit 14; }
( cd "\$W" && ./install.sh 9>&- ) </dev/null > "\$LOG" 2>&1 || { tail -20 "\$LOG"; exit 13; }
grep -A5 "web client was not built" "\$LOG" && exit 16
$launchd_check
sleep 10
vendetta notify status | head -1
EOF
}

# However this ends, the log says so; only a verified update sets result to 0.
result=1
trap 'ended agent "Deploy $tag: the update of $place to $short" "$run.log"' EXIT

if [ "$mode" = "start" ]; then
    exec > "$run.log" 2>&1
    [ "${cwd#/}" != "$cwd" ] || { echo "FAIL [agent_after]: host $place needs an absolute cwd (its own path)"; exit 1; }
    now_state=$(installed) || { echo "FAIL [agent_after]: cannot read the coordinator's workers"; exit 1; }
    echo "start $(date +%T) $commit; host $place now: $now_state"
    if [[ "$now_state" == "linked $short"* ]]; then
        if [ -z "$(ls -A "$unfinished" 2>/dev/null)" ]; then
            echo "already on $short"
            result=0
            exit 0
        fi
        echo "on $short, but its last update did not finish: again"
    fi
    # Over SSH an install that left the worker down can be repaired.
    if [ -z "$host_ssh" ] && [[ "$now_state" != linked* ]]; then
        echo "FAIL [agent_after]: $place ($worker_id) is not linked ($now_state)"
        exit 1
    fi

    # Skip if another update agent for this worker is already running.
    if [ -z "$host_ssh" ] && python3 -c '
import json, sys
d = json.loads(sys.argv[1])
agents = d["agents"] if isinstance(d, dict) else d
wid = sys.argv[2]
sys.exit(0 if any(wid in json.dumps(a) and (a.get("title") or "").startswith("Host update") and a.get("state") == "running" for a in agents) else 1)
' "$(vendetta agent list 2>/dev/null)" "$worker_id"; then
        echo "FAIL [agent_after]: another update of $place is under way: nothing done"
        exit 1
    fi

    if [ -n "$host_ssh" ]; then
        echo "over ssh $host_ssh"
        detach "deploy-agent-$place-$tag" -- bash "$self" "$commit" "$tag" "$state_dir" "$host_json" ssh \
            || { echo "FAIL [agent_after]: not started; the update tagged $tag may still be running"; exit 1; }
        trap - EXIT
        exit 0
    fi
    script=$(update_script)
    # Its own name, so that a rerun never reads an earlier agent's reply.
    name="Host update $place $short $(date +%H%M%S)"
    printf '%s\n' "$script" > "$run.script"
    prompt="You are the host update for a deploy. Save the script below to a temporary file via mktemp, run it in the background, and poll its output every 30 s until it exits. Change nothing else, and do not edit the script. Reply with its last 20 lines of output exactly as printed; the last one is \`script-exit\` and a number.

\`\`\`bash
$script
\`\`\`"
    out=$(vendetta agent create --place "$place" --provider "$provider" --login "$login" --cwd "$cwd" --ephemeral --name "$name" --prompt "$prompt" 2>&1 || true)
    key=$(python3 -c '
import json, sys
d = json.loads(sys.argv[1])
agents = d["agents"] if isinstance(d, dict) else d
title = sys.argv[2]
print(next((a["conversation_key"] for a in agents if (a.get("title") or "") == title), ""))
' "$(vendetta agent list 2>/dev/null)" "$name")

    if [ -z "$key" ]; then
        echo "$out" | tail -5
        echo "FAIL [agent_after]: no agent started on $place"
        exit 1
    fi
    echo "agent $key"
    detach "deploy-agent-$place-$tag" -- bash "$self" "$commit" "$tag" "$state_dir" "$host_json" poll "$key" \
        || { echo "FAIL [agent_after]: not started; the update tagged $tag may still be running"; exit 1; }
    trap - EXIT
    exit 0
fi

exec >> "$run.log" 2>&1
mkdir -p "$unfinished"
earlier=0
[ ! -e "$unfinished/$tag" ] || earlier=1
touch "$unfinished/$tag"
status=0
if [ "$mode" = "ssh" ]; then
    update_script > "$run.script"
    over_ssh "$host_ssh" "$run.script" "$run.ssh.log" || status=$?
else
    over_agent "$place" "$key" || status=$?
fi
if [ "$status" = 0 ]; then
    for _ in $(seq 1 12); do
        [[ "$(installed)" == "linked $short"* ]] && { result=0; break; }
        sleep 5
    done
    if [ "$result" = 0 ]; then
        # It finished what the runs before it left; one that began since speaks for itself.
        find "$unfinished" -type f ! -newer "$unfinished/$tag" -delete
    else
        echo "FAIL [agent_after]: installed, but $place is not linked at $short"
    fi
elif [ "$status" = 9 ] && [ "$earlier" = 0 ]; then
    rm -f "$unfinished/$tag"
fi
echo "host $place now: $(installed)"
exit "$result"
