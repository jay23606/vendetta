#!/usr/bin/env python3
"""Tests scripts/deploy/: a dry-run round against a fake [deploy] config and git repo, then
agent_after.sh and tf_after.sh for real with stand-ins on PATH (`ssh` runs the script it is given in
a folder that plays the Mac). No real hosts, no logins, no network."""

import json
import os
import select
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPTS = ROOT / "scripts" / "deploy"


def run(cmd: list[str], **kwargs) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, text=True, capture_output=True, **kwargs)


def git(cwd: Path, *args: str) -> str:
    res = run(["git", "-C", str(cwd), *args])
    if res.returncode != 0:
        raise AssertionError(f"git {' '.join(args)} failed: {res.stderr}")
    return res.stdout.strip()


# Each stand-in reads its orders from files in $T.
STAND_INS = {
    "ssh": """
echo "$*" >> "$T/ssh.calls"
echo "${SSH_AUTH_SOCK:-}" > "$T/ssh.agent"
if [ -e "$T/lost" ]; then
    # The connection goes once the script has done its work there.
    [ "$(cat "$T/lost")" = before ] || HOME="$T/mac" PATH="$T/mac/.local/bin:/usr/bin:/bin" bash -s
    [ "$(cat "$T/lost")" = late ] && exit 124  # as `timeout` does at the limit
    exit 255
fi
HOME="$T/mac" PATH="$T/mac/.local/bin:/usr/bin:/bin:/sshd-only" exec bash -s
""",
    # Runs the unit to its end, so a test needs no waiting; a name already taken is refused.
    "systemd-run": """
[ -z "${SSH_AUTH_SOCK:-}" ] || case " $* " in *" --setenv=SSH_AUTH_SOCK "*) ;; *) unset SSH_AUTH_SOCK;; esac
while [[ "$1" == -* ]]; do
    case "$1" in --unit=*) unit="${1#--unit=}";; -p) shift;; esac
    shift
done
mkdir "$T/units/$unit" 2>/dev/null || { echo "Unit $unit.service was already loaded" >&2; exit 1; }
trap 'rmdir "$T/units/$unit"' EXIT
"$@" || true
""",
    "vendetta": """
case "$1 $2" in
    "coordinator workers") printf '{"workers":[{"id":"w1","state":"linked","revision":"%s"}]}' "$(cat "$T/revision")" ;;
    "agent list") cat "$T/agents.json" ;;
    "agent create")
        while [ $# -gt 0 ]; do case "$1" in --name) name="$2";; --prompt) prompt="$2";; esac; shift; done
        printf '{"agents":[{"title":"%s","conversation_key":"k1","state":"idle"}]}' "$name" > "$T/agents.json"
        sed -n '/^```bash$/,/^```$/{//!p}' <<<"$prompt" > "$T/agent.script"
        HOME="$T/mac" PATH="$T/mac/.local/bin:/usr/bin:/bin" bash "$T/agent.script" </dev/null > "$T/agent.out" 2>&1 || true ;;
    "secret exec")
        while [ "$1" != -- ]; do shift; done; shift
        case "$*" in
            *testflight-upload.py*) "$@" ;;
            *filter?version?*) echo '{"data":[{"attributes":{"version":"8","processingState":"VALID"}}]}' ;;
            *) echo '{"data":[{"attributes":{"version":"7"}}]}' ;;
        esac ;;
esac
""",
    "sleep": "",
    "launchctl": '[ ! -e "$T/not-loaded" ]',
    "plutil": 'cat "${@: -1}"',  # the test's plist is the PATH itself
    "scp": 'cp "$2" "${3#*:}"',
    "shasum": 'shift 2; exec sha256sum "$@"',
}

# The commit's own install.sh and iOS scripts, as the Mac runs them.
INSTALL = """#!/bin/bash
[ ! -e "$T/reads-stdin" ] || cat > "$T/install.stdin"
echo "$PATH" > "$T/install.path"
git rev-parse HEAD >> "$T/installs"
# The worker relinks well before the install ends.
git rev-parse HEAD > "$T/revision"
if [ -p "$T/hold" ]; then
    mv "$T/hold" "$T/held"
    echo installing > "$T/started"
    read -r _ < "$T/held"
    git rev-parse HEAD > "$T/head-after-hold"
fi
[ ! -e "$T/install.out" ] || cat "$T/install.out"
[ ! -e "$T/install.fails" ] || { echo "web build failed"; exit 1; }
"""
IOS = {
    "kit.sh": '[ ! -e "$T/reads-stdin" ] || cat > "$T/kit.stdin"; [ ! -e "$T/kit.fails" ] || { echo "kit failed"; exit 1; }\n',
    "build-ipa.sh": 'echo "ipa of $(git rev-parse HEAD)" > "$1"\n',
    "sign-ipa.sh": 'cp "$1" "$2"\n',
    "testflight-upload.py": "import os, shutil, sys\n"
    "t = os.environ['T']\n"
    "if os.path.exists(t + '/upload.fails'): sys.exit('refused')\n"
    "shutil.copy(sys.argv[1], t + '/uploaded')\n",
}
SSH = {"ssh": "mac-ssh", "launchd_labels": ["dev.vendetta.notify"]}


class Remote:
    """This host's repository and state, and the Mac's checkout, workers and launchd plist."""

    def __init__(self, base: Path):
        self.base = base
        self.repo, self.mac, self.state = base / "repo", base / "mac", base / "state"
        bin_dir = base / "bin"
        for d in (self.repo, self.mac / ".local", bin_dir, base / "units", base / "signing"):
            d.mkdir(parents=True)
        for name, body in STAND_INS.items():
            (bin_dir / name).write_text(f"#!/bin/bash\n{body}\n")
            (bin_dir / name).chmod(0o755)
        (self.mac / ".local" / "bin").symlink_to(bin_dir)
        self.env = {**os.environ, "T": str(base), "PATH": f"{bin_dir}:{os.environ['PATH']}",
                    "SSH_AUTH_SOCK": str(base / "agent.sock")}
        self.env.pop("XDG_STATE_HOME", None)
        self.write("agents.json", '{"agents":[]}')

        git(self.repo, "init", "-q", "-b", "main")
        git(self.repo, "config", "user.name", "Test")
        git(self.repo, "config", "user.email", "test@example.com")
        scripts = self.repo / "ios" / "scripts"
        scripts.mkdir(parents=True)
        for path, text in [(self.repo / "install.sh", INSTALL), *((scripts / n, t) for n, t in IOS.items())]:
            path.write_text(text if text.startswith("#!") or path.suffix == ".py" else f"#!/bin/bash\n{text}")
            path.chmod(0o755)
        self.first = self.commit("first")
        self.second = self.commit("second")
        self.write("revision", self.first)
        self.cwd = self.mac / "vendetta"
        res = run(["git", "clone", "-q", str(self.repo), str(self.cwd)])
        assert res.returncode == 0, res.stderr
        agents = self.mac / "Library" / "LaunchAgents"
        agents.mkdir(parents=True)
        self.worker_path = f"{self.mac}/.provider tool/bin:{self.mac}/.local/bin:/usr/bin:/bin"
        (agents / "dev.vendetta.notify.plist").write_text(self.worker_path)

    def write(self, name: str, text: str = "") -> None:
        (self.base / name).write_text(text)

    def read(self, name: str) -> str:
        path = self.base / name
        return path.read_text().strip() if path.exists() else ""

    def clear(self, *names: str) -> None:
        for name in names:
            (self.base / name).unlink()

    def commit(self, text: str) -> str:
        (self.repo / "ios" / "app").write_text(text)
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-q", "-m", text)
        return git(self.repo, "rev-parse", "HEAD")

    def update_cmd(self, commit: str, tag: str, keys: dict) -> list[str]:
        host = {"name": "m", "place": "mac", "worker_id": "w1", "cwd": str(self.cwd), **keys}
        return ["bash", str(SCRIPTS / "agent_after.sh"), commit, tag, str(self.state), json.dumps(host), "start"]

    def update(self, commit: str, tag: str, keys: dict = SSH) -> tuple[str, str]:
        """Updates the Mac; the log and its last line."""
        run(self.update_cmd(commit, tag, keys), env=self.env, timeout=30)
        return self.log(f"agent-mac-{tag}")

    def testflight(self, tag: str, keys: dict) -> tuple[str, str]:
        tf = {"build_cwd": str(self.cwd), "signing_dir": str(self.base / "signing"), "app_id": "1",
              "asc_key_secret": "ref", "upload_ssh": "here", **keys}
        run(["bash", str(SCRIPTS / "tf_after.sh"), str(self.repo), self.second, self.first, tag, str(self.state),
             json.dumps(tf), "start"], env=self.env, timeout=30)
        return self.log(f"tf-{tag}")

    def log(self, name: str) -> tuple[str, str]:
        text = (self.state / "logs" / f"{name}.log").read_text()
        return text, (text.splitlines() or [""])[-1]


def expect(got: tuple[str, str], last: str, *texts: str) -> None:
    log, end = got
    assert end == last, f"expected {last!r} at the end of:\n{log}"
    for text in texts:
        assert text in log, f"missing {text!r} in:\n{log}"


def update_succeeds(r: Remote) -> None:
    expect(r.update(r.second, "t1"), "agent-done 0")
    assert r.read("installs") == r.second
    path = r.read("install.path")
    assert path.startswith(r.worker_path + ":"), f"the worker's PATH is not first: {path}"
    assert path.endswith("/sshd-only") and len(set(path.split(":"))) == len(path.split(":")), path
    assert r.read("ssh.agent") == r.env["SSH_AUTH_SOCK"], "the detached ssh has no SSH agent"
    calls = r.read("ssh.calls")
    for option in ("BatchMode=yes", "ConnectTimeout=", "ServerAliveInterval="):
        assert option in calls, calls
    # The next run at the commit has nothing to do.
    expect(r.update(r.second, "t2"), "agent-done 0", "already on")
    assert r.read("installs") == r.second


def update_fails_after_the_worker_relinked(r: Remote) -> None:
    r.write("install.fails")
    expect(r.update(r.second, "t1"), "agent-done 1", "web build failed", "exit 13")
    assert r.read("revision") == r.second
    # A rerun at the commit repairs it.
    r.clear("install.fails")
    expect(r.update(r.second, "t2"), "agent-done 0", "did not finish")
    assert r.read("installs").split() == [r.second] * 2


def update_leaves_a_job_or_the_web_client_out(r: Remote) -> None:
    r.write("not-loaded")
    expect(r.update(r.second, "t1"), "agent-done 1", "dev.vendetta.notify is not loaded", "exit 15")
    r.clear("not-loaded")
    r.write("install.out", "The web client was not built. Install, then rerun install.sh:\n  - Bun\n")
    expect(r.update(r.second, "t2"), "agent-done 1", "web client was not built", "- Bun")


def update_is_not_failed_by_a_stale_log(r: Remote) -> None:
    logs = r.state / "logs"
    logs.mkdir(parents=True)
    (logs / "agent-mac-t1.ssh.log").write_text("old failure\nssh exit 13\n")
    log = r.update(r.second, "t1")
    expect(log, "agent-done 0")
    assert "old failure" not in log[0], log[0]


def update_loses_the_connection(r: Remote) -> None:
    # Lost after the install: the worker is on the commit, and still nothing says how it ended.
    for when in ("before", "after", "late"):
        r.write("lost", when)
        expect(r.update(r.second, f"lost-{when}"), "agent-done 1", "may still be running")
    r.clear("lost")
    expect(r.update(r.second, "t2"), "agent-done 0", "did not finish")


def two_updates_at_once(r: Remote) -> None:
    for fifo in ("hold", "started"):
        os.mkfifo(r.base / fifo)
    # Both ends open, so nothing here or there blocks on a side that never comes.
    hold, started = (os.open(r.base / fifo, os.O_RDWR) for fifo in ("hold", "started"))
    r.write("revision", "0" * 40)
    first = subprocess.Popen(r.update_cmd(r.first, "t1", SSH), env=r.env)
    try:
        assert select.select([started], [], [], 30)[0], "the first update never installed"
        expect(r.update(r.second, "t2"), "agent-done 1", "nothing done")
        expect(r.update(r.first, "t1"), "agent-done 1", "may still be running")
        assert r.read("installs") == r.first, "both installed"
    finally:
        os.write(hold, b"go\n")
        first.wait(30)
        os.close(hold)
        os.close(started)
    expect(r.log("agent-mac-t1"), "agent-done 0")
    assert r.read("head-after-hold") == r.first, "the second round moved the first's worktree"
    expect(r.update(r.second, "t3"), "agent-done 0")


def update_without_ssh_uses_an_agent(r: Remote) -> None:
    expect(r.update(r.second, "t1", {}), "agent-done 0", "agent k1", "agent deleted")
    assert r.read("installs") == r.second and not r.read("ssh.calls")


def a_tool_that_reads_its_input_leaves_the_script_alone(r: Remote) -> None:
    # Over SSH that input is the rest of the script, which would then end early with status 0.
    r.write("reads-stdin")
    r.write("not-loaded")
    expect(r.update(r.second, "t1"), "agent-done 1", "exit 15")
    expect(r.testflight("t1", {"build_ssh": "mac-ssh"}), "tf-done 0")
    assert not r.read("install.stdin") and not r.read("kit.stdin")


def testflight_succeeds(r: Remote) -> None:
    expect(r.testflight("t1", {"build_ssh": "mac-ssh"}), "tf-done 0", "checksum matches", "build 8: VALID")
    assert r.read("uploaded") == f"ipa of {r.second}"
    assert "ServerAliveInterval=" in r.read("ssh.calls")


def testflight_never_ships_a_stale_ipa(r: Remote) -> None:
    for name, keys in {"ssh": {"build_ssh": "mac-ssh"}, "agent": {"build_place": "mac"}}.items():
        # The IPA arrives but is not uploaded, so the next build takes the same number.
        r.write("upload.fails")
        expect(r.testflight(f"{name}1", keys), "tf-done 1", "upload failed")
        r.clear("upload.fails")
        r.write("kit.fails")
        for tag in (f"{name}1", f"{name}2"):
            log = r.testflight(tag, keys)
            assert not r.read("uploaded"), f"an earlier build's IPA was uploaded:\n{log[0]}"
            expect(log, "tf-done 1", *(["kit failed", "exit 24"] if name == "ssh" else ["no IPA after"]))
        r.clear("kit.fails")


def testflight_loses_the_connection(r: Remote) -> None:
    for when in ("before", "after"):
        r.write("lost", when)
        expect(r.testflight(f"lost-{when}", {"build_ssh": "mac-ssh"}), "tf-done 1", "may still be running")
        assert not r.read("uploaded")


def testflight_without_ssh_uses_an_agent(r: Remote) -> None:
    expect(r.testflight("t1", {"build_place": "mac"}), "tf-done 0", "agent k1", "agent deleted")
    assert r.read("uploaded") == f"ipa of {r.second}" and not r.read("ssh.calls")


REMOTE_TESTS = [
    update_succeeds,
    update_fails_after_the_worker_relinked,
    update_leaves_a_job_or_the_web_client_out,
    update_is_not_failed_by_a_stale_log,
    update_loses_the_connection,
    two_updates_at_once,
    update_without_ssh_uses_an_agent,
    a_tool_that_reads_its_input_leaves_the_script_alone,
    testflight_succeeds,
    testflight_never_ships_a_stale_ipa,
    testflight_loses_the_connection,
    testflight_without_ssh_uses_an_agent,
]


def run_remote(test) -> str:
    """Runs TEST in a folder of its own; what went wrong, or nothing."""
    with tempfile.TemporaryDirectory() as tmp:
        try:
            test(Remote(Path(tmp)))
        except (AssertionError, OSError, subprocess.TimeoutExpired) as e:
            return f"{type(e).__name__}: {e}"
    return ""


def main() -> int:
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp)
        repo = base / "repo"
        wt_root = base / "repo-wt"
        wt = wt_root / "deploy"
        home = base / "home"
        bin_dir = home / ".local" / "bin"
        state_home = base / "state"
        repo.mkdir()
        bin_dir.mkdir(parents=True)

        env = {**os.environ, "HOME": str(home), "XDG_STATE_HOME": str(state_home)}

        git(repo, "init", "-b", "main")
        git(repo, "config", "user.name", "Test")
        git(repo, "config", "user.email", "test@example.com")
        (repo / "README.md").write_text("hi\n")
        git(repo, "add", "README.md")
        git(repo, "commit", "-m", "init")
        commit = git(repo, "rev-parse", "HEAD")
        git(repo, "worktree", "add", "--detach", str(wt), commit)

        cfg_path = base / "config.toml"
        cfg_path.write_text(f"""
[plugins.app]
port = 9999

[deploy]
repo = "{repo}"

[deploy.hosts.primary]
role = "local"
build = true
install = true
web = true

[deploy.hosts.remote_coord]
role = "ssh"
ssh = "user@coord.example"
target = "aarch64-unknown-linux-gnu"
glibc = "2.41"
packages = ["vendetta", "vendetta-app"]
web = true

[deploy.hosts.remote_builder]
role = "agent"
place = "build-mac"
provider = "test-provider"
login = "test-login"
cwd = "~/src/vendetta"
worker_id = "worker-placeholder"

[deploy.probes]
provider = "claude"
targets = [{{ name = "host", project = "vendetta", cwd = "{wt}" }}]

[deploy.people]
enabled = true

[deploy.testflight]
enabled = true
build_place = "build-mac"
ios_after_checks = true
""")

        # 1. Config check & dump-json (verifies derived worktree, bin_dir, web_url)
        res = run([sys.executable, str(SCRIPTS / "config.py"), "--config", str(cfg_path), "check"], env=env)
        assert res.returncode == 0, res.stderr
        res = run([sys.executable, str(SCRIPTS / "config.py"), "--config", str(cfg_path), "dump-json"], env=env)
        assert res.returncode == 0, res.stderr
        parsed = json.loads(res.stdout)
        assert set(parsed["hosts"].keys()) == {"primary", "remote_coord", "remote_builder"}
        assert parsed["worktree"] == str(wt)
        assert parsed["web_url"] == "http://127.0.0.1:9999/"

        # 2. Invalid config rejected
        bad_cfg = base / "bad.toml"
        bad_cfg.write_text('[deploy.hosts.x]\nrole = "ssh"\n')
        res = run([sys.executable, str(SCRIPTS / "config.py"), "--config", str(bad_cfg), "check"], env=env)
        assert res.returncode != 0
        assert "requires 'ssh'" in res.stderr

        # 3. Full dry-run round
        res = run(["bash", str(SCRIPTS / "round.sh"), commit, "r1", "--config", str(cfg_path), "--dry-run"], env=env)
        assert res.returncode == 0, f"stdout:\n{res.stdout}\nstderr:\n{res.stderr}"
        for expected in (
            f"checkout ok: {commit}",
            "[dry-run] build_local.sh",
            "[dry-run] build_ssh.sh",
            "[dry-run] tests/run.py --tier deploy",
            "[dry-run] staged rollback dir",
            "[dry-run] gate_then.sh",
            "remote_active.sh",
            "[dry-run] tests/slot ./install.sh",
            "[dry-run] tests/slot scripts/deploy-web.sh --url http://127.0.0.1:9999/",
            f"[dry-run] git -C {wt} push origin {commit}:refs/heads/main",
            "round-done r1",
        ):
            assert expected in res.stdout, f"missing {expected!r} in:\n{res.stdout}"

        # 4. Dry-run rollback
        res = run(["bash", str(SCRIPTS / "round.sh"), "--rollback", "r1", "--config", str(cfg_path), "--dry-run"], env=env)
        assert res.returncode == 0, res.stderr
        assert "rollback-done r1" in res.stdout

        # 5. Dirty worktree fails checkout check
        (wt / "dirty.txt").write_text("x\n")
        res = run(["bash", str(SCRIPTS / "round.sh"), commit, "r2", "--config", str(cfg_path), "--dry-run"], env=env)
        assert res.returncode != 0
        assert "FAIL [checkout]:" in res.stderr

        # 6. exe_check on empty bin_dir
        res = run([sys.executable, str(SCRIPTS / "exe_check.py"), "--bin-dir", str(bin_dir)], env=env)
        assert res.returncode == 0, res.stderr
        assert "0 current" in res.stdout

    print("deploy_round: all dry-run checks passed")
    with ThreadPoolExecutor(4) as pool:
        results = list(pool.map(run_remote, REMOTE_TESTS))
    for test, error in zip(REMOTE_TESTS, results):
        print(f"FAIL {test.__name__}: {error}" if error else f"ok {test.__name__}")
    failed = any(results)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
