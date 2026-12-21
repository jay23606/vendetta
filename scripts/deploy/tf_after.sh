#!/usr/bin/env bash
# TestFlight pipeline when ios/ changed:
# 1. Build unsigned IPA on build_ssh over SSH, or else on build_place via an ephemeral agent;
#    copy IPA + sha256 to stage_dir.
# 2. Verify sha256, sign with ios/scripts/sign-ipa.sh and signing_dir (a folder on this host).
# 3. Upload with ios/scripts/testflight-upload.py and the App Store Connect key, wait for VALID.
# The key comes from the asc_*_secret references through `vendetta secret exec` when set, or else from
# asc_key_json (key_id, issuer_id) and asc_key_file on this host. Keys never leave this host.
# `start` mode detaches the rest: `ssh` mode runs the build, `poll` mode waits for the agent's reply. The log
# ends with `tf-done STATUS`.
# Usage: tf_after.sh REPO COMMIT LAST TAG STATE_DIR TF_JSON start|ssh|poll [N] [AGENT_KEY]
set -euo pipefail
# Absolute, so the detached poller finds this script from any working directory.
self="$(readlink -f "$0")"
. "$(dirname "$self")/remote.sh"

repo="${1:?}"
commit="${2:?}"
last="${3:?}"
tag="${4:?}"
state_dir="${5:?}"
tf_json="${6:?}"
mode="${7:-start}"
build_num="${8:-}"
key="${9:-}"

log_dir="$state_dir/logs"
mkdir -p "$log_dir"

tf_get() {
    python3 -c 'import json,os,sys; d=json.loads(sys.argv[1]); v=d.get(sys.argv[2],""); print(os.path.expanduser(str(v)))' "$tf_json" "$1"
}

build_place=$(tf_get build_place)
# build_cwd is a path on build_place: never expanded here.
build_cwd=$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("build_cwd",""))' "$tf_json")
build_provider=$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("build_provider","omp"))' "$tf_json")
build_ssh=$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("build_ssh",""))' "$tf_json")
build_login=$(python3 -c 'import json,sys; print(json.loads(sys.argv[1]).get("build_login","claude"))' "$tf_json")
build_worktree="$(dirname "$build_cwd")/$(basename "$build_cwd")-wt/testflight"
# Per round: a build number is reused until one is uploaded, so another round's IPA can bear it.
stage_dir="$state_dir/testflight/$tag"
# The commit of the last build App Store Connect accepted: a build that failed is made up for by the
# next round, whatever that one changes.
shipped="$state_dir/testflight.commit"
# How the build host reaches this one to copy the IPA back (ssh destination).
upload_host=$(tf_get upload_ssh); upload_host=${upload_host:-$(id -un)@$(uname -n)}
app_id=$(tf_get app_id)
signing_dir=$(tf_get signing_dir)
asc_key_json=$(tf_get asc_key_json)
asc_key_file=$(tf_get asc_key_file)
asc_key_id_secret=$(tf_get asc_key_id_secret)
asc_issuer_id_secret=$(tf_get asc_issuer_id_secret)
asc_key_secret=$(tf_get asc_key_secret)

# Runs CMD with ASC_KEY_ID, ASC_ISSUER_ID and ASC_KEY_FILE or ASC_KEY_P8 set.
with_asc() {
    if [ -z "$asc_key_secret" ] && [ -n "$asc_key_file" ]; then
        ASC_KEY_ID=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["key_id"])' "$asc_key_json") \
        ASC_ISSUER_ID=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["issuer_id"])' "$asc_key_json") \
        ASC_KEY_FILE="$asc_key_file" "$@"
    else
        vendetta secret exec \
            --env ASC_KEY_ID="$asc_key_id_secret" \
            --env ASC_ISSUER_ID="$asc_issuer_id_secret" \
            --env ASC_KEY_P8="$asc_key_secret" -- "$@"
    fi
}

asc_get() {
    local path="$1"
    with_asc python3 -c '
import base64, json, os, subprocess, tempfile, time, urllib.request, sys

def jwt():
    now = int(time.time())
    hdr = base64.urlsafe_b64encode(json.dumps({"alg":"ES256","kid":os.environ["ASC_KEY_ID"],"typ":"JWT"}).encode()).rstrip(b"=").decode()
    pay = base64.urlsafe_b64encode(json.dumps({"iss":os.environ["ASC_ISSUER_ID"],"iat":now,"exp":now+600,"aud":"appstoreconnect-v1"}).encode()).rstrip(b"=").decode()
    inp = f"{hdr}.{pay}".encode()
    if os.environ.get("ASC_KEY_FILE"):
        sig = subprocess.check_output(["openssl","dgst","-sha256","-sign",os.environ["ASC_KEY_FILE"]], input=inp)
    else:
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write(os.environ["ASC_KEY_P8"]); kp = f.name
        try:
            sig = subprocess.check_output(["openssl","dgst","-sha256","-sign",kp], input=inp)
        finally:
            os.unlink(kp)
    def r32(b, i):
        assert b[i] == 0x02; n = b[i+1]; return int.from_bytes(b[i+2:i+2+n],"big").to_bytes(32,"big"), i+2+n
    at = 2 if sig[1] < 0x80 else 3
    r, at = r32(sig, at); s, _ = r32(sig, at)
    return f"{hdr}.{pay}." + base64.urlsafe_b64encode(r+s).rstrip(b"=").decode()

req = urllib.request.Request("https://api.appstoreconnect.apple.com" + sys.argv[1], headers={"Authorization": "Bearer " + jwt()})
with urllib.request.urlopen(req, timeout=30) as resp:
    sys.stdout.write(resp.read().decode())
' "$path"
}

# The build, as run on the build host.
build_script() {
    local copy_cmd
    copy_cmd="scp -q \"\$O\" \"$upload_host:$stage_dir/vendetta-\$N.ipa\" && scp -q \"\$O.sha256\" \"$upload_host:$stage_dir/vendetta-\$N.ipa.sha256\""
    locked_script "$build_worktree" <<EOF
C=$commit; N=$build_num; W=$build_worktree
TMP=\$(mktemp -d)
O=\$TMP/vendetta-\$N.ipa
git -C "$build_cwd" fetch -q origin main 9>&- || exit 20
[ -d "\$W" ] || git -C "$build_cwd" worktree add -q --detach "\$W" \$C || exit 21
git -C "\$W" checkout -q --detach \$C || exit 22
cd "\$W/ios" || exit 23
scripts/kit.sh apple </dev/null 9>&- > "\$TMP/kit.log" 2>&1 || { tail -20 "\$TMP/kit.log"; exit 24; }
KIT_BUILT=1 IPA_LOG="\$TMP/xcode.log" scripts/build-ipa.sh "\$O" \$N </dev/null 9>&- > "\$TMP/build.log" 2>&1 || { tail -20 "\$TMP/build.log"; exit 25; }
shasum -a 256 "\$O" | cut -d' ' -f1 > "\$O.sha256"
( $copy_cmd ) 9>&- || exit 26
echo "built and copied vendetta-\$N.ipa (\$(cat "\$O.sha256"))"
EOF
}

# An IPA a rerun of this round finds staged is an earlier build's.
clear_staged() { rm -f "$stage_dir/vendetta-$build_num.ipa" "$stage_dir/vendetta-$build_num.ipa.sha256"; }

# However this ends, the log says so; only an accepted build sets result to 0.
result=1
trap 'ended tf "Deploy $tag: TestFlight for ${commit:0:12}" "$log_dir/tf-$tag.log"' EXIT

detach_self() {
    detach "deploy-tf-$tag" --slice=vendetta_tests.slice -p Nice=19 -- \
        bash "$self" "$repo" "$commit" "$last" "$tag" "$state_dir" "$tf_json" "$@" \
        || { echo "FAIL [testflight]: not started; the build tagged $tag may still be running"; exit 1; }
    trap - EXIT
    exit 0
}

if [ "$mode" = "start" ]; then
    exec > "$log_dir/tf-$tag.log" 2>&1
    [ -n "$build_cwd" ] && [ "${build_cwd#/}" != "$build_cwd" ] || { echo "FAIL [testflight]: build_cwd must be an absolute path on ${build_ssh:-$build_place}"; exit 1; }
    [ -d "$signing_dir" ] || { echo "FAIL [testflight]: signing_dir $signing_dir is not a folder"; exit 1; }
    if [ -z "$asc_key_secret" ] && [ -n "$asc_key_file" ]; then
        [ -f "$asc_key_file" ] && [ -f "$asc_key_json" ] || { echo "FAIL [testflight]: asc_key_file or asc_key_json missing"; exit 1; }
    fi
    if base=$(cat "$shipped" 2>/dev/null) && git -C "$repo" rev-parse -q --verify "$base^{commit}" >/dev/null; then
        last="$base"
    fi
    echo "start $(date +%T) $commit (diff from $last)"
    for c in "$last" "$commit"; do
        git -C "$repo" rev-parse -q --verify "$c^{commit}" >/dev/null \
            || { echo "FAIL [testflight]: $c is not a commit in $repo"; exit 1; }
    done
    # The first round starts the record, so that its own failure is made up for too.
    git -C "$repo" rev-parse "$last^{commit}" > "$shipped"
    if git -C "$repo" diff --quiet "$last" "$commit" -- ios/; then
        echo "no ios/ change: skipped"
        result=0
        exit 0
    fi
    last_build=$(asc_get "/v1/builds?filter[app]=$app_id&sort=-uploadedDate&limit=20" | python3 -c '
import json, sys
print(max(int(b["attributes"]["version"]) for b in json.load(sys.stdin)["data"]))
') || { echo "FAIL [testflight]: App Store Connect unreadable"; exit 1; }
    build_num=$((last_build + 1))
    echo "build $build_num (App Store Connect highest is $last_build)"
    mkdir -p "$stage_dir"

    if [ -n "$build_ssh" ]; then
        echo "over ssh $build_ssh"
        detach_self ssh "$build_num"
    fi
    clear_staged
    script=$(build_script)
    # Its own name, so that a rerun never reads an earlier agent's reply.
    name="Host update TestFlight $build_num $(date +%H%M%S)"
    printf '%s\n' "$script" > "$log_dir/tf-$tag.script"
    prompt="You are the TestFlight build for a deploy. Save the script below to a temporary file via mktemp, run it in the background, and poll its output every 60 s until it exits. Change nothing else, and do not edit the script. Reply with its last 20 lines exactly as printed; the last one is \`script-exit\` and a number.

\`\`\`bash
$script
\`\`\`"
    out=$(vendetta agent create --place "$build_place" --provider "$build_provider" --login "$build_login" --cwd "$build_cwd" --ephemeral --name "$name" --prompt "$prompt" 2>&1 || true)
    key=$(python3 -c '
import json, sys
d = json.loads(sys.argv[1])
agents = d["agents"] if isinstance(d, dict) else d
title = sys.argv[2]
print(next((a["conversation_key"] for a in agents if (a.get("title") or "") == title), ""))
'  "$(vendetta agent list 2>/dev/null)" "$name")
    if [ -z "$key" ]; then
        echo "$out" | tail -5
        echo "FAIL [testflight]: no build agent started"
        exit 1
    fi
    echo "agent $key"
    detach_self poll "$build_num" "$key"
fi

exec >> "$log_dir/tf-$tag.log" 2>&1
ipa="$stage_dir/vendetta-$build_num.ipa"
if [ "$mode" = "ssh" ]; then
    clear_staged
    build_script > "$log_dir/tf-$tag.script"
    over_ssh "$build_ssh" "$log_dir/tf-$tag.script" "$log_dir/tf-$tag.ssh.log" || exit 1
else
    over_agent "$build_place" "$key" "$ipa.sha256" || exit 1
fi
[ -s "$ipa.sha256" ] || { echo "FAIL [testflight]: the build ended without copying its IPA here"; exit 1; }
[ "$(sha256sum "$ipa" | cut -d' ' -f1)" = "$(cat "$ipa.sha256")" ] || { echo "FAIL [testflight]: checksum mismatch"; exit 1; }
echo "$(date +%T) IPA $build_num arrived, checksum matches"

scripts_dir="$stage_dir/scripts-$build_num"
mkdir -p "$scripts_dir"
git -C "$repo" archive "$commit" ios/scripts | tar -x -C "$scripts_dir" || exit 1

SIGNING_DIR="$signing_dir" bash "$scripts_dir/ios/scripts/sign-ipa.sh" "$ipa" "$stage_dir/appstore-$build_num.ipa" \
    > "$stage_dir/sign-$build_num.log" 2>&1 || { tail -5 "$stage_dir/sign-$build_num.log"; echo "FAIL [testflight]: signing failed"; exit 1; }
echo "$(date +%T) signed"

up=0
with_asc timeout 4200 python3 -I "$scripts_dir/ios/scripts/testflight-upload.py" "$stage_dir/appstore-$build_num.ipa" \
    > "$stage_dir/upload-$build_num.log" 2>&1 || up=$?
if [ "$up" = 3 ]; then
    tail -2 "$stage_dir/upload-$build_num.log"
    echo "$(date +%T) uploaded; Apple is still processing build $build_num"
elif [ "$up" != 0 ]; then
    tail -5 "$stage_dir/upload-$build_num.log"; echo "FAIL [testflight]: upload failed"; exit 1
else
    echo "$(date +%T) uploaded"
fi

s="PROCESSING"
for _ in $(seq 1 120); do
    s=$(asc_get "/v1/builds?filter[app]=$app_id&filter[version]=$build_num&limit=1" | python3 -c '
import json, sys
d = json.load(sys.stdin).get("data", [])
print(d[0]["attributes"]["processingState"] if d else "absent")
' || echo "error")
    [ "$s" = "VALID" ] && break
    [ "$s" = "INVALID" ] || [ "$s" = "FAILED" ] && break
    sleep 15
done
echo "$(date +%T) build $build_num: $s"
if [ "$s" = "VALID" ]; then
    echo "$commit" > "$shipped"
    result=0
    exit 0
fi
[ "$s" = "PROCESSING" ] && echo "FAIL [testflight]: build $build_num still processing" || echo "FAIL [testflight]: App Store Connect did not accept build $build_num ($s)"
exit 1
