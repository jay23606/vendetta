#!/usr/bin/env python3
"""Sample every live Claude agent's state once a second until the stop file appears.
Prints each change of state, and any sample where an agent reads unknown or its
helper heartbeat is older than 5 s. Exits non-zero if any bad samples occurred."""

import glob
import json
import os
import subprocess
import sys
import time


def state_dir() -> str:
    xdg = os.environ.get("XDG_STATE_HOME")
    return os.path.join(xdg or os.path.expanduser("~/.local/state"), "vendetta")


def main() -> int:
    if len(sys.argv) < 2:
        print("usage: watch_claude.py STOP_FILE", file=sys.stderr)
        return 2
    stop = sys.argv[1]
    home = state_dir()
    uid = os.getuid()
    last: dict[int, str] = {}
    bad: list[tuple[str, int, str, int | None]] = []
    start = time.time()

    while not os.path.exists(stop):
        t = time.strftime("%H:%M:%S", time.gmtime())
        try:
            out = subprocess.run(
                ["vendetta", "agent", "list"], capture_output=True, text=True, timeout=10
            ).stdout
            d = json.loads(out)
            agents = d.get("agents", d) if isinstance(d, dict) else d
        except Exception as e:
            print(t, "list failed", str(e)[:80], flush=True)
            time.sleep(1)
            continue

        now = time.time() * 1000
        for a in agents:
            if "claude" not in str(a.get("provider")) or not a.get("pid"):
                continue
            pid = a["pid"]
            beat = None
            for f in (
                glob.glob(f"{home}/claude-native-{pid}-*.json")
                + glob.glob(f"/run/user/{uid}/vendetta/native/*/claude-native-{pid}-*.json")
            ):
                try:
                    with open(f, encoding="utf-8") as fh:
                        beat = int((now - json.load(fh).get("heartbeat_ms", 0)) / 1000)
                except Exception:
                    pass
            state = a["state"]
            if last.get(pid) != state:
                print(t, pid, (a.get("title") or "")[:28], last.get(pid), "->", state, "beat", beat, flush=True)
                last[pid] = state
            if state == "unknown" or beat is None or beat > 5:
                bad.append((t, pid, state, beat))
                print(t, "BAD", pid, state, "beat", beat, flush=True)
        time.sleep(1)

    print("samples over", int(time.time() - start), "s; bad samples:", len(bad), flush=True)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
