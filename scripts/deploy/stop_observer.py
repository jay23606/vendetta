#!/usr/bin/env python3
"""Started just before a worker restart: records when each old child exits and, at
2 s, 5 s, and 8 s, the threads (name, state, wchan) of the worker and surviving children.
Usage: stop_observer.py WORKER_PID OUT_DIR"""

import subprocess
import sys
import time
from pathlib import Path


def main() -> int:
    if len(sys.argv) < 3:
        print("usage: stop_observer.py WORKER_PID OUT_DIR", file=sys.stderr)
        return 2
    w, out_dir = int(sys.argv[1]), Path(sys.argv[2])
    out_dir.mkdir(parents=True, exist_ok=True)
    with (out_dir / "observer.txt").open("w") as out:
        def log(*a: object) -> None:
            print(*a, file=out, flush=True)

        kids: dict[int, str] = {}
        try:
            tasks = list(Path(f"/proc/{w}/task").iterdir())
        except OSError:
            tasks = []
        for t in tasks:
            try:
                ps = (t / "children").read_text().split()
            except OSError:
                ps = []
            for p in ps:
                try:
                    kids[int(p)] = Path(f"/proc/{p}/comm").read_text().strip()
                except OSError:
                    pass
        log("worker", w, "children", len(kids))

        t0 = time.time()
        snaps = [2.0, 5.0, 8.0]
        while Path(f"/proc/{w}").exists() and time.time() - t0 < 40:
            t = time.time() - t0
            for p in list(kids):
                try:
                    z = Path(f"/proc/{p}/stat").read_text().split(")")[1].split()[0] == "Z"
                except OSError:
                    z = True
                if z:
                    log(f"{t:5.2f}s exited {kids.pop(p)} {p}")
            if snaps and t > snaps[0]:
                snaps.pop(0)
                n = int(t)
                log(f"== {t:.2f}s alive: {sorted(kids.items())}")
                now: list[str] = []
                for task in Path(f"/proc/{w}/task").glob("*"):
                    try:
                        now += (task / "children").read_text().split()
                    except OSError:
                        pass
                for p in now:
                    try:
                        cmd = Path(f"/proc/{p}/cmdline").read_bytes().replace(bytes(1), b" ").decode(errors="replace")[:160]
                        log(f"   child now {p} {cmd}")
                    except OSError:
                        pass
                ss = subprocess.run(["ss", "-xpn"], capture_output=True, text=True).stdout
                mine = [l for l in ss.splitlines() if f"pid={w}," in l]
                inodes = {l.split()[5] for l in mine if len(l.split()) > 5}
                log(f"   unix sockets of the worker: {len(mine)}")
                for l in ss.splitlines():
                    parts = l.split()
                    if len(parts) > 7 and parts[7] in inodes and f"pid={w}," not in l:
                        log("   peer", " ".join(parts[4:])[:200])
                for pid in [w, *kids]:
                    rows = []
                    for task in sorted(Path(f"/proc/{pid}/task").glob("*")):
                        try:
                            stat = (task / "stat").read_text().split(")")[1].split()
                            rows.append(
                                f"{task.name} {(task / 'comm').read_text().strip()} "
                                f"start={stat[19]} {stat[0]} {(task / 'wchan').read_text()}"
                            )
                        except OSError:
                            pass
                    (out_dir / f"threads-{n}s-{pid}.txt").write_text("\n".join(rows) + "\n")
            time.sleep(0.05)
        log(f"{time.time() - t0:.2f}s worker gone")
    return 0


if __name__ == "__main__":
    sys.exit(main())
