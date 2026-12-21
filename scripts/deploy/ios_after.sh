#!/usr/bin/env bash
# Runs post-push iOS Linux checks (`deploy = "after"`) in a dedicated warm worktree,
# serialized with a lockfile.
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

. "$(dirname "$(readlink -f "$0")")/remote.sh"
trap 'ended ios "Deploy $tag: the iOS checks on ${commit:0:9}" "$log_dir/ios-$tag.log"' EXIT

exec 9>"$state_dir/ios.lock"
flock 9

echo "start $(date +%T) $commit (diff from $last)"
if [ ! -d "$worktree" ]; then
    git -C "$repo" worktree add -q --detach "$worktree" "$commit" || fail "cannot add the worktree $worktree"
    python3 "$worktree/tests/fixtures/seed_target.py" "$worktree" || true
fi
git -C "$worktree" checkout -q --detach "$commit" || fail "cannot check out $commit in $worktree"
[ -z "$(git -C "$worktree" status --porcelain)" ] || fail "$worktree is not clean at $commit"

cd "$worktree"
result=0
nice -n 19 python3 tests/run.py --tier deploy --changed "$last" --after --jobs 1 --run || result=$?
reason=$(grep -E '^failed: ' "$log_dir/ios-$tag.log" | sed 's/^failed: //' | paste -sd ',' || true)
reason="${reason:-exit $result}"
exit "$result"
