#!/usr/bin/env bash
# Post-push people update: optionally waits for sandbox-image CI, then runs `vendetta people update`
# serialized by a lockfile.
# Usage: people_after.sh COMMIT TAG STATE_DIR BIN_DIR BUILD_JOBS [CI_URL_TEMPLATE] [CI_WAIT_SECS]
set -euo pipefail

commit="${1:?}"
tag="${2:?}"
state_dir="${3:?}"
bin_dir="${4:?}"
build_jobs="${5:-4}"
ci_url_tpl="${6:-}"
ci_wait_secs="${7:-1800}"

log_dir="$state_dir/logs"
mkdir -p "$log_dir"
exec > "$log_dir/people-$tag.log" 2>&1

export PATH="$bin_dir:$HOME/.cargo/bin:/usr/local/bin:/usr/bin:$PATH"
script_dir="$(dirname "$(readlink -f "$0")")"
. "$script_dir/remote.sh"

if [ -n "$ci_url_tpl" ]; then
    api="${ci_url_tpl//\{commit\}/$commit}"
    start=$(date +%s)
    ci=""
    while [ $(( $(date +%s) - start )) -lt "$ci_wait_secs" ]; do
        r=$(curl -fsS --max-time 20 "$api" | jq -r '.workflow_runs[0] // empty | "\(.status) \(.conclusion)"' 2>/dev/null || true)
        case "$r" in
            "completed success") ci="success"; break ;;
            completed*) ci="failed ($r)"; break ;;
            "") [ $(( $(date +%s) - start )) -gt 300 ] && { ci="no run for this commit"; break; } ;;
        esac
        sleep 60
    done
    [ -n "$ci" ] || ci="still running after $((ci_wait_secs / 60)) min"
    echo "sandbox-image CI: $ci after $(( ($(date +%s) - start) / 60 )) min"
fi

set +e
flock "$state_dir/people.lock" env CARGO_BUILD_JOBS="$build_jobs" vendetta people update
e=$?
set -e
python3 "$script_dir/exe_check.py" --bin-dir "$bin_dir" | tail -5 || true
echo "people-done $e"
[ "$e" = 0 ] || alert_agent "Deploy $tag: the people update failed with exit $e. Log: $log_dir/people-$tag.log"
exit "$e"
