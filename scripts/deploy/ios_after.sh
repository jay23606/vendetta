#!/usr/bin/env bash
# Runs post-push iOS Linux checks (`deploy = "after"`) in a dedicated warm worktree,
# serialized with a lockfile, alerting DEPLOY_AGENT on failure.
# Usage: ios_after.sh REPO WORKTREE COMMIT LAST TAG STATE_DIR
set -euo pipefail

repo="${1:?}"
worktree="${2:?}"
commit="${3:?}"
last="${4:?}"
tag="${5:?}"
state_dir="${6:?}"

log_dir="$state_dir/logs"
mkdir -p "$log_dir"
exec > "$log_dir/ios-$tag.log" 2>&1

exec 9>"$state_dir/ios.lock"
flock 9

echo "start $(date +%T) $commit (diff from $last)"
if [ ! -d "$worktree" ]; then
    git -C "$repo" worktree add -q --detach "$worktree" "$commit" || { echo "ios-done 1"; exit 1; }
    python3 "$worktree/tests/fixtures/seed_target.py" "$worktree" || true
fi
git -C "$worktree" checkout -q --detach "$commit"
if [ -n "$(git -C "$worktree" status --porcelain)" ]; then
    echo "FAIL [ios_after]: worktree not clean at $commit"
    echo "ios-done 1"
    exit 1
fi

cd "$worktree"
set +e
nice -n 19 python3 tests/run.py --tier deploy --changed "$last" --after --jobs 1 --run
e=$?
set -e
echo "end $(date +%T)"
if [ "$e" != 0 ]; then
    failed=$(grep -E '^failed: ' "$log_dir/ios-$tag.log" | sed 's/^failed: //' | paste -sd ',' | cut -c1-160 || true)
    if [ -n "${DEPLOY_AGENT:-}" ]; then
        VENDETTA_AGENT="$DEPLOY_AGENT" vendetta alert --sound alarm \
            "Deploy $tag: iOS checks failed on ${commit:0:9}: ${failed:-exit $e}. Log: $log_dir/ios-$tag.log" || true
    fi
fi
echo "ios-done $e"
exit "$e"
