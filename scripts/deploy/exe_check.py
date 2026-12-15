#!/usr/bin/env python3
"""List this user's processes running a Vendetta binary from bin_dir whose file was
replaced or deleted since they started (/proc/PID/exe differs from the installed file).
With --unit, only stale processes of that systemd unit fail the check; others (person workers,
detached jobs that restart on their own) are listed."""

import argparse
import os
import sys


def check_stale(bin_dir: str) -> tuple[int, list[tuple[str, str, str, str]]]:
    bin_dir = os.path.realpath(os.path.expanduser(bin_dir))
    uid = os.getuid()
    stale, ok = [], 0
    for pid in filter(str.isdigit, os.listdir("/proc")):
        try:
            if os.stat(f"/proc/{pid}").st_uid != uid:
                continue
            exe = os.readlink(f"/proc/{pid}/exe")
        except OSError:
            continue
        path = exe.removesuffix(" (deleted)")
        if not path.startswith(bin_dir + "/") or not os.path.basename(path).startswith("vendetta"):
            continue
        try:
            running = os.stat(f"/proc/{pid}/exe")
            installed = os.stat(path)
            same = (running.st_dev, running.st_ino) == (installed.st_dev, installed.st_ino)
        except OSError:
            same = False
        if same:
            ok += 1
            continue
        try:
            with open(f"/proc/{pid}/cgroup", encoding="utf-8", errors="replace") as f:
                unit = next((l.split("/")[-1] for l in f.read().splitlines() if l.startswith("0::")), "")
        except OSError:
            unit = ""
        try:
            with open(f"/proc/{pid}/cmdline", "rb") as f:
                args = f.read().replace(b"\0", b" ").decode(errors="replace")[:100]
        except OSError:
            args = ""
        stale.append((pid, os.path.basename(path), unit, args))
    return ok, stale


def main() -> int:
    parser = argparse.ArgumentParser(description="Check for stale Vendetta processes")
    parser.add_argument("--bin-dir", default="~/.local/bin", help="Installed binary directory")
    parser.add_argument("--unit", default="", help="Fail only on stale processes of this unit")
    args = parser.parse_args()
    ok, stale = check_stale(args.bin_dir)
    print(f"{ok} current")
    for s in stale:
        print("STALE", *s)
    failing = [s for s in stale if not args.unit or s[2] == args.unit]
    return 1 if failing else 0


if __name__ == "__main__":
    sys.exit(main())
