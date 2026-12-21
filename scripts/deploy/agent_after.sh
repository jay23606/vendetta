#!/usr/bin/env bash
# Updates a remote host: over SSH when the host sets `ssh` (the script runs in `bash -s`, so the
# login shell does not matter), else by creating an ephemeral Vendetta agent on --place.
# `start` mode runs in the foreground (create_agent requires a terminal); `poll` mode runs detached.
# Usage: agent_after.sh COMMIT TAG STATE_DIR HOST_JSON start|poll [AGENT_KEY]
set -euo pipefail
# Absolute, so the detached poller finds this script from any working directory.
self="$(readlink -f "$0")"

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
[ -n "$cwd" ] && [ "${cwd#/}" != "$cwd" ] || { echo "FAIL [agent_after]: host $place needs an absolute cwd (its own path)"; exit 1; }
worktree="$(dirname "$cwd")/$(basename "$cwd")-wt/deploy-agent"
worker_id=$(read_field worker_id)
coord_ssh=$(read_field coordinator_ssh)
host_ssh=$(read_field ssh)
launchd_csv=$(python3 -c 'import json,sys; print(",".join(json.loads(sys.argv[1]).get("launchd_labels", [])))' "$host_json")

installed() {
    local out
    if [ -n "$coord_ssh" ]; then
        out=$(ssh "$coord_ssh" 'XDG_RUNTIME_DIR=/run/user/$(id -u) ~/.local/bin/vendetta coordinator workers --json')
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

if [ "$mode" = "start" ]; then
    exec > "$log_dir/agent-$place-$tag.log" 2>&1
    now_state=$(installed)
    echo "start $(date +%T) $commit; host $place now: $now_state"
    if [[ "$now_state" == "linked $short"* ]]; then
        echo "already on $short"
        echo "agent-done 0"
        exit 0
    fi
    if [[ "$now_state" != linked* ]]; then
        echo "FAIL [agent_after]: $place ($worker_id) is not linked ($now_state)"
        echo "agent-done 1"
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
        echo "another host update for $place is under way: skipped"
        echo "agent-done 0"
        exit 0
    fi

    launchd_check=""
    if [ -n "$launchd_csv" ]; then
        launchd_check="for n in ${launchd_csv//,/ }; do launchctl print gui/\$(id -u)/\$n >/dev/null 2>&1 || { echo \"\$n is not loaded\"; exit 15; }; done"
    fi

    script=$(cat <<EOF
set -u
export PATH=\$HOME/.cargo/bin:\$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:\$PATH
C=$commit
W=$worktree
REPO=$cwd
LOG="\${XDG_STATE_HOME:-\$HOME/.local/state}/vendetta/host-deploy.log"
mkdir -p "\$(dirname "\$LOG")"
git -C "\$REPO" fetch -q origin main || exit 10
[ -d "\$W" ] || git -C "\$REPO" worktree add -q --detach "\$W" \$C || exit 11
git -C "\$W" checkout -q --detach \$C || exit 12
for i in \$(seq 1 720); do
  busy=\$(vendetta agent list 2>/dev/null | python3 -c 'import json,sys
d=json.load(sys.stdin); d=d["agents"] if isinstance(d,dict) else d
print(sum(1 for a in d if not a.get("worker") and a.get("state")=="running" and "Host update" not in (a.get("title") or "") and "TestFlight" not in (a.get("title") or "")))')
  [ "\$busy" = 0 ] && break
  sleep 5
done
[ "\$busy" = 0 ] || { echo "agents still mid-turn after 60 min: not installed"; exit 14; }
( cd "\$W" && ./install.sh ) > "\$LOG" 2>&1 || { tail -20 "\$LOG"; exit 13; }
$launchd_check
sleep 10
vendetta notify status | head -1
EOF
)
    printf '%s\n' "$script" > "$log_dir/agent-$place-$tag.script"
    if [ -n "$host_ssh" ]; then
        echo "over ssh $host_ssh"
        run_ssh="ssh -o BatchMode=yes $(printf '%q' "$host_ssh") bash -s < $(printf '%q' "$log_dir/agent-$place-$tag.script") >> $(printf '%q' "$log_dir/agent-$place-$tag.ssh.log") 2>&1; echo \"ssh exit \$?\" >> $(printf '%q' "$log_dir/agent-$place-$tag.ssh.log")"
        if command -v systemd-run >/dev/null 2>&1; then
            systemd-run --user --quiet --collect --unit="deploy-ssh-$place-$tag" bash -c "$run_ssh"
            systemd-run --user --quiet --collect --unit="deploy-agent-$place-$tag" bash "$self" "$commit" "$tag" "$state_dir" "$host_json" poll
        else
            bash -c "$run_ssh" &
            bash "$self" "$commit" "$tag" "$state_dir" "$host_json" poll &
        fi
        exit 0
    fi
    prompt="You are the host update for a deploy. Save the script below to a temporary file via mktemp, run it in the background, and poll its output every 30 s until it exits. Change nothing else, and do not edit the script. Reply with the script's exit status and last 20 lines of output.

\`\`\`bash
$script
\`\`\`"
    out=$(vendetta agent create --place "$place" --provider "$provider" --login "$login" --cwd "$cwd" --ephemeral --name "Host update $place $short" --prompt "$prompt" 2>&1 || true)
    key=$(python3 -c '
import json, sys
d = json.loads(sys.argv[1])
agents = d["agents"] if isinstance(d, dict) else d
title = sys.argv[2]
print(next((a["conversation_key"] for a in agents if (a.get("title") or "") == title), ""))
' "$(vendetta agent list 2>/dev/null)" "Host update $place $short")

    if [ -z "$key" ]; then
        echo "$out" | tail -5
        echo "FAIL [agent_after]: no agent started on $place"
        echo "agent-done 1"
        exit 1
    fi
    echo "agent $key"
    if command -v systemd-run >/dev/null 2>&1; then
        systemd-run --user --quiet --collect --unit="deploy-agent-$place-$tag" bash "$self" "$commit" "$tag" "$state_dir" "$host_json" poll "$key"
    else
        bash "$self" "$commit" "$tag" "$state_dir" "$host_json" poll "$key" &
    fi
    exit 0
fi

exec >> "$log_dir/agent-$place-$tag.log" 2>&1
e=1
for _ in $(seq 1 540); do
    sleep 10
    if [[ "$(installed)" == "linked $short"* ]]; then
        e=0
        break
    fi
    # Over SSH, a script that ended without the worker on the commit has failed.
    if [ -z "$key" ] && grep -q '^ssh exit' "$log_dir/agent-$place-$tag.ssh.log" 2>/dev/null; then
        sleep 30
        [[ "$(installed)" == "linked $short"* ]] && e=0
        break
    fi
done
echo "host $place now: $(installed)"
if [ -n "$key" ]; then
    vendetta agent messages "$key" 2>/dev/null | tail -25 || true
    vendetta agent delete "$key" >/dev/null 2>&1 && echo "agent deleted" || echo "agent left to auto-delete"
else
    tail -25 "$log_dir/agent-$place-$tag.ssh.log" 2>/dev/null || true
fi
echo "end $(date +%T)"
echo "agent-done $e"
exit "$e"
