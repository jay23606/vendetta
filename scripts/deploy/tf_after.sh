#!/usr/bin/env bash
# TestFlight pipeline when ios/ changed:
# 1. Build unsigned IPA on build_ssh over SSH, or else on build_place via an ephemeral agent;
#    copy IPA + sha256 to stage_dir.
# 2. Verify sha256, sign with ios/scripts/sign-ipa.sh and signing_dir (a folder on this host).
# 3. Upload with ios/scripts/testflight-upload.py and the App Store Connect key, wait for VALID.
# The key comes from the asc_*_secret references through `vendetta secret exec` when set, or else from
# asc_key_json (key_id, issuer_id) and asc_key_file on this host. Keys never leave this host.
# Usage: tf_after.sh REPO COMMIT LAST TAG STATE_DIR TF_JSON start|poll [N] [AGENT_KEY]
set -euo pipefail
# Absolute, so the detached poller finds this script from any working directory.
self="$(readlink -f "$0")"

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
stage_dir="$state_dir/testflight"
# How build_place reaches this host to copy the IPA back (ssh destination).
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

if [ "$mode" = "start" ]; then
    exec > "$log_dir/tf-$tag.log" 2>&1
    [ -n "$build_cwd" ] && [ "${build_cwd#/}" != "$build_cwd" ] || { echo "FAIL [testflight]: build_cwd must be an absolute path on $build_place"; echo "tf-done 1"; exit 1; }
    [ -d "$signing_dir" ] || { echo "FAIL [testflight]: signing_dir $signing_dir is not a folder"; echo "tf-done 1"; exit 1; }
    if [ -z "$asc_key_secret" ] && [ -n "$asc_key_file" ]; then
        [ -f "$asc_key_file" ] && [ -f "$asc_key_json" ] || { echo "FAIL [testflight]: asc_key_file or asc_key_json missing"; echo "tf-done 1"; exit 1; }
    fi
    echo "start $(date +%T) $commit (diff from $last)"
    for c in "$last" "$commit"; do
        git -C "$repo" rev-parse -q --verify "$c^{commit}" >/dev/null \
            || { echo "FAIL [testflight]: $c is not a commit in $repo"; echo "tf-done 1"; exit 1; }
    done
    if git -C "$repo" diff --quiet "$last" "$commit" -- ios/; then
        echo "no ios/ change: skipped"
        echo "tf-done 0"
        exit 0
    fi
    last_build=$(asc_get "/v1/builds?filter[app]=$app_id&sort=-uploadedDate&limit=20" | python3 -c '
import json, sys
print(max(int(b["attributes"]["version"]) for b in json.load(sys.stdin)["data"]))
') || { echo "FAIL [testflight]: App Store Connect unreadable"; echo "tf-done 1"; exit 1; }
    build_num=$((last_build + 1))
    echo "build $build_num (App Store Connect highest is $last_build)"
    mkdir -p "$stage_dir"

    copy_cmd="scp -q \"\$O\" \"$upload_host:$stage_dir/vendetta-\$N.ipa\" && scp -q \"\$O.sha256\" \"$upload_host:$stage_dir/vendetta-\$N.ipa.sha256\""

    script=$(cat <<EOF
set -u
C=$commit; N=$build_num; W=$build_worktree
TMP=\$(mktemp -d)
O=\$TMP/vendetta-\$N.ipa
export PATH=\$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:\$PATH
git -C "$build_cwd" fetch -q origin main || exit 20
[ -d "\$W" ] || git -C "$build_cwd" worktree add -q --detach "\$W" \$C || exit 21
git -C "\$W" checkout -q --detach \$C || exit 22
cd "\$W/ios" || exit 23
scripts/kit.sh apple > "\$TMP/kit.log" 2>&1 || { tail -20 "\$TMP/kit.log"; exit 24; }
KIT_BUILT=1 IPA_LOG="\$TMP/xcode.log" scripts/build-ipa.sh "\$O" \$N > "\$TMP/build.log" 2>&1 || { tail -20 "\$TMP/build.log"; exit 25; }
shasum -a 256 "\$O" | cut -d' ' -f1 > "\$O.sha256"
$copy_cmd || exit 26
echo "built and copied vendetta-\$N.ipa (\$(cat "\$O.sha256"))"
EOF
)
    printf '%s\n' "$script" > "$log_dir/tf-$tag.script"
    if [ -n "$build_ssh" ]; then
        echo "over ssh $build_ssh"
        run_ssh="ssh -o BatchMode=yes $(printf '%q' "$build_ssh") bash -s < $(printf '%q' "$log_dir/tf-$tag.script") > $(printf '%q' "$log_dir/tf-$tag.ssh.log") 2>&1; echo \"ssh exit \$?\" >> $(printf '%q' "$log_dir/tf-$tag.ssh.log")"
        if command -v systemd-run >/dev/null 2>&1; then
            systemd-run --user --quiet --collect --unit="deploy-tf-ssh-$tag" --slice=vendetta_tests.slice -p Nice=19 bash -c "$run_ssh"
            systemd-run --user --quiet --collect --unit="deploy-tf-$tag" --slice=vendetta_tests.slice -p Nice=19 \
                bash "$self" "$repo" "$commit" "$last" "$tag" "$state_dir" "$tf_json" poll "$build_num"
        else
            bash -c "$run_ssh" &
            bash "$self" "$repo" "$commit" "$last" "$tag" "$state_dir" "$tf_json" poll "$build_num" &
        fi
        exit 0
    fi
    prompt="You are the TestFlight build for a deploy. Save the script below to a temporary file via mktemp, run it in the background, and poll its output every 60 s until it exits. Change nothing else, and do not edit the script. Reply with the script's exit status and last 20 lines.

\`\`\`bash
$script
\`\`\`"
    out=$(vendetta agent create --place "$build_place" --provider "$build_provider" --login "$build_login" --cwd "$build_cwd" --ephemeral --name "Host update TestFlight $build_num" --prompt "$prompt" 2>&1 || true)
    key=$(python3 -c '
import json, sys
d = json.loads(sys.argv[1])
agents = d["agents"] if isinstance(d, dict) else d
title = sys.argv[2]
print(next((a["conversation_key"] for a in agents if (a.get("title") or "") == title), ""))
'  "$(vendetta agent list 2>/dev/null)" "Host update TestFlight $build_num")
    if [ -z "$key" ]; then
        echo "$out" | tail -5
        echo "FAIL [testflight]: no build agent started"
        echo "tf-done 1"
        exit 1
    fi
    echo "agent $key"
    if command -v systemd-run >/dev/null 2>&1; then
        systemd-run --user --quiet --collect --unit="deploy-tf-$tag" --slice=vendetta_tests.slice -p Nice=19 \
            bash "$self" "$repo" "$commit" "$last" "$tag" "$state_dir" "$tf_json" poll "$build_num" "$key"
    else
        bash "$self" "$repo" "$commit" "$last" "$tag" "$state_dir" "$tf_json" poll "$build_num" "$key" &
    fi
    exit 0
fi

exec >> "$log_dir/tf-$tag.log" 2>&1
ipa="$stage_dir/vendetta-$build_num.ipa"
finish() {
    if [ -n "$key" ]; then
        vendetta agent messages "$key" 2>/dev/null | tail -25 || true
        vendetta agent delete "$key" >/dev/null 2>&1 && echo "agent deleted" || echo "agent left to auto-delete"
    else
        tail -25 "$log_dir/tf-$tag.ssh.log" 2>/dev/null || true
    fi
    echo "end $(date +%T)"
    echo "tf-done $1"
    exit "$1"
}

for _ in $(seq 1 540); do
    [ -s "$ipa.sha256" ] && break
    # Over SSH, a build that ended without copying the IPA has failed.
    [ -z "$key" ] && grep -q '^ssh exit' "$log_dir/tf-$tag.ssh.log" 2>/dev/null && { sleep 5; break; }
    sleep 10
done
[ -s "$ipa.sha256" ] || { echo "FAIL [testflight]: no IPA after 90 min"; finish 1; }
[ "$(sha256sum "$ipa" | cut -d' ' -f1)" = "$(cat "$ipa.sha256")" ] || { echo "FAIL [testflight]: checksum mismatch"; finish 1; }
echo "$(date +%T) IPA $build_num arrived, checksum matches"

scripts_dir="$stage_dir/scripts-$build_num"
mkdir -p "$scripts_dir"
git -C "$repo" archive "$commit" ios/scripts | tar -x -C "$scripts_dir" || finish 1

SIGNING_DIR="$signing_dir" bash "$scripts_dir/ios/scripts/sign-ipa.sh" "$ipa" "$stage_dir/appstore-$build_num.ipa" \
    > "$stage_dir/sign-$build_num.log" 2>&1 || { tail -5 "$stage_dir/sign-$build_num.log"; echo "FAIL [testflight]: signing failed"; finish 1; }
echo "$(date +%T) signed"

up=0
with_asc timeout 4200 python3 -I "$scripts_dir/ios/scripts/testflight-upload.py" "$stage_dir/appstore-$build_num.ipa" \
    > "$stage_dir/upload-$build_num.log" 2>&1 || up=$?
if [ "$up" = 3 ]; then
    tail -2 "$stage_dir/upload-$build_num.log"
    echo "$(date +%T) uploaded; Apple is still processing build $build_num"
elif [ "$up" != 0 ]; then
    tail -5 "$stage_dir/upload-$build_num.log"; echo "FAIL [testflight]: upload failed"; finish 1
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
[ "$s" = "VALID" ] && finish 0
[ "$s" = "PROCESSING" ] && echo "FAIL [testflight]: build $build_num still processing"
finish 1
