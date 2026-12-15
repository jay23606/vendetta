#!/usr/bin/env python3
"""Dry-run test for scripts/deploy/ against a fake [deploy] config and git repo.
No real hosts, no logins, no network."""

import json
import os
import subprocess
import sys
import tempfile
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
    return 0


if __name__ == "__main__":
    sys.exit(main())
