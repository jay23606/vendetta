#!/usr/bin/env python3
"""tests/fixtures/crate_cache.py RUSTC ARGS...: compiles one of our crates (incremental) for
tests/fixtures/rustc-wrapper, with the checkout at the fixed path, and shares its type checks
between checkouts.

rustc runs with the checkout mounted at VENDETTA_FIXED_ROOT (~/.cache/vendetta/checkout), in a
bwrap mount namespace of its own: every checkout's compiles then read the same paths, so rustc's
incremental caches in a copy of one checkout's target stay valid in another's (tests/worktree).
Only the arguments and working folder move there; the environment keeps the real paths, so what a
crate builds in (CARGO_MANIFEST_DIR, CARGO_BIN_EXE_*) names the real checkout. The dep-info rustc
writes is turned back to the real paths for cargo. VENDETTA_FIXED_ROOT=0, or no bwrap, compiles in
place.

A type check (`--emit=dep-info,metadata`: cargo check, clippy) is a function of its arguments
(the same in every checkout, at the fixed path), the compiler, the crates it links (by content),
the files its dep-info names and the environment variables it read. Its `.rmeta`, `.d` and what it
printed are kept in VENDETTA_CRATE_CACHE_DIR (~/.cache/vendetta/crate-cache) under that key, and a
checkout that asks for the same check gets a reflink copy and the same messages, rustc never run.
rustc's incremental folder is left as it was: a stale one only makes its next compile redo more.
Which files and variables a crate reads is known after it compiled, so a first key (arguments,
compiler, linked crates) names the input lists its compiles had, and each list gives a full key.
Paths of the checkout in what is kept stand for any checkout's. Compiles with code (builds, tests)
are not kept. VENDETTA_CRATE_CACHE=0 turns it off; VENDETTA_CRATE_CACHE_SIZE caps it (20G), the
entries least recently used going first. Each compile adds a line to its log.jsonl."""
import fcntl
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

VERSION = b'crate-cache 1\0'
ROOT = '\0ROOT\0'
FIXED = '\0FIXED\0'
FICLONE = 0x40049409
MANIFESTS = 8


def mapped(arg, real, fixed):
    if arg == real:
        return fixed
    return arg.replace(real + '/', fixed + '/')


def unmapped(path, real, fixed):
    return real + path[len(fixed):] if path == fixed or path.startswith(fixed + '/') else path


def emits(args):
    for i, arg in enumerate(args):
        if arg == '--emit' and i + 1 < len(args):
            return set(args[i + 1].split(','))
        if arg.startswith('--emit='):
            return set(arg[7:].split(','))
    return set()


def out_dir(args):
    for i, arg in enumerate(args):
        if arg == '--out-dir' and i + 1 < len(args):
            return args[i + 1]
        if arg.startswith('--out-dir='):
            return arg[10:]
    return None


def digest(path):
    with open(path, 'rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def compiler(store, tool):
    """The compiler's identity: its version, kept by its path, size and modification time."""
    path = shutil.which(tool) or tool
    st = os.stat(path)
    stamp = f'{path}\0{st.st_size}\0{st.st_mtime_ns}\0'
    kept = store / 'c' / hashlib.sha256(stamp.encode()).hexdigest()
    try:
        return kept.read_text()
    except OSError:
        pass
    version = stamp + subprocess.run([path, '-vV'], capture_output=True, text=True, timeout=30, check=True).stdout
    tmp = f'{kept}.{os.getpid()}.tmp'
    Path(tmp).write_text(version)
    os.replace(tmp, kept)
    return version


def first_key(store, tool, args, real, fixed):
    """Arguments (argument files read), the compiler and linked crates' contents."""
    h = hashlib.sha256(VERSION)
    h.update(compiler(store, tool).encode())
    words = []
    for arg in args:
        if arg.startswith('@') and os.path.isfile(arg[1:]):
            words += Path(arg[1:]).read_text().split('\n')
        else:
            words.append(arg)
    extern = False
    for word in words:
        if extern or word.startswith('--extern='):
            spec = word[9:] if word.startswith('--extern=') else word
            name, _, path = spec.partition('=')
            if path:
                word = f'--extern {name}={digest(unmapped(path, real, fixed))}'
        extern = word == '--extern'
        h.update(word.encode() + b'\0')
    for name in ('RUSTC_BOOTSTRAP', 'RUSTC_WORKSPACE_WRAPPER'):
        h.update(f'{name}={os.environ.get(name)}\0'.encode())
    return h.hexdigest()


def dep_info(text):
    """The files a dep-info names (the rules' targets and prerequisites) and its env-dep lines."""
    targets, files, env = [], [], {}
    for line in text.splitlines():
        if line.startswith('# env-dep:'):
            name, eq, value = line[10:].partition('=')
            env[name] = value.replace('\\n', '\n').replace('\\\\', '\\') if eq else None
            continue
        if not line or line.startswith('#'):
            continue
        parts = re.split(r'(?<!\\): ?', line, maxsplit=1)
        if len(parts) != 2:
            continue
        targets.append(parts[0].replace('\\ ', ' '))
        files += [f.replace('\\ ', ' ') for f in re.split(r'(?<!\\) ', parts[1]) if f]
    return targets, files, env


def full_key(first, inputs, real):
    """The first key with the contents of the input list's files and its variables' values now;
    None when a file is gone."""
    h = hashlib.sha256(first.encode())
    for name in inputs['files']:
        path = name if os.path.isabs(name) else os.path.join(real, name)
        try:
            h.update(f'{name}\0{digest(path)}\0'.encode())
        except OSError:
            return None
    for name in inputs['env']:
        value = os.environ.get(name)
        h.update(f'{name}\0{None if value is None else value.replace(real, ROOT)}\0'.encode())
    return h.hexdigest()


def clone(src, dest):
    """dest as a reflink copy of src (a plain one where the filesystem has none), put in place whole."""
    tmp = f'{dest}.{os.getpid()}.tmp'
    with open(src, 'rb') as s, open(tmp, 'wb') as d:
        try:
            fcntl.ioctl(d.fileno(), FICLONE, s.fileno())
        except OSError:
            shutil.copyfileobj(s, d)
    os.replace(tmp, dest)


def log(store, **entry):
    try:
        with open(store / 'log.jsonl', 'a') as f:
            f.write(json.dumps({'t': round(time.time(), 3), **entry}) + '\n')
    except OSError:
        pass


def crate(args):
    return f"{option(args, 'crate-name')}{' (test)' if '--test' in args else ''}"


def restore(store, first, real, fixed, outdir):
    """Puts a kept check's outputs in outdir and prints its messages; whether one was there."""
    try:
        lists = json.loads((store / 'm' / first).read_text())
    except (OSError, ValueError):
        return False
    for inputs in lists:
        key = full_key(first, inputs, real)
        entry = store / 'e' / key if key else None
        if not entry or not (entry / 'meta.json').exists():
            continue
        meta = json.loads((entry / 'meta.json').read_text())
        try:
            for i, name in enumerate(meta['outputs']):
                dest = os.path.join(outdir, name)
                if name.endswith('.d'):
                    text = (entry / str(i)).read_text().replace(ROOT, real)
                    tmp = f'{dest}.{os.getpid()}.tmp'
                    Path(tmp).write_text(text)
                    os.replace(tmp, dest)
                else:
                    clone(entry / str(i), dest)
        except OSError:
            continue
        os.utime(entry / 'meta.json')
        sys.stderr.buffer.write(meta['stderr'].replace(FIXED, fixed).replace(ROOT, real).encode(
            errors='surrogateescape'))
        sys.stderr.buffer.flush()
        return meta
    return False


def option(args, name):
    """The value of rustc's `-C name=VALUE` or `--name VALUE`."""
    for i, arg in enumerate(args[:-1]):
        nxt = args[i + 1]
        if arg == '-C' and nxt.startswith(name + '='):
            return nxt[len(name) + 1:]
        if arg == '-C' + name or arg == f'--{name}':
            return nxt.removeprefix(name + '=') if arg.startswith('-C') else nxt
        if arg.startswith(f'-C{name}='):
            return arg[len(name) + 3:]
    return None


def keep(store, first, args, real, outdir, stderr, seconds):
    """Keeps a check's outputs under its key and the input list under its first key."""
    name = f"{option(args, 'crate-name')}{option(args, 'extra-filename') or ''}.d"
    targets, files, env = dep_info(Path(outdir, name).read_text())
    outputs = sorted({os.path.basename(t) for t in targets if os.path.dirname(t) == outdir})
    if not outputs or any(not os.path.isfile(os.path.join(outdir, n)) for n in outputs):
        return None
    rel = sorted({os.path.relpath(f, real) if f.startswith(real + '/') else f for f in files
                  if not (os.path.dirname(f) == outdir and os.path.basename(f) in outputs)})
    inputs = {'files': rel, 'env': sorted(env)}
    key = full_key(first, inputs, real)
    if not key:
        return None
    entry = store / 'e' / key
    if not entry.exists():
        tmp = Path(tempfile.mkdtemp(dir=store / 'tmp'))
        for i, name in enumerate(outputs):
            src = os.path.join(outdir, name)
            if name.endswith('.d'):
                (tmp / str(i)).write_text(Path(src).read_text().replace(real, ROOT))
            else:
                clone(src, tmp / str(i))
        meta = {'outputs': outputs, 'stderr': stderr, 'seconds': round(seconds, 3)}
        (tmp / 'meta.json').write_text(json.dumps(meta))
        try:
            os.rename(tmp, entry)
        except OSError:
            shutil.rmtree(tmp, ignore_errors=True)
    manifest = store / 'm' / first
    with open(store / 'm' / f'{first}.lock', 'w') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        try:
            lists = json.loads(manifest.read_text())
        except (OSError, ValueError):
            lists = []
        lists = [inputs] + [x for x in lists if x != inputs][:MANIFESTS - 1]
        tmp = f'{manifest}.{os.getpid()}.tmp'
        Path(tmp).write_text(json.dumps(lists))
        os.replace(tmp, manifest)
    return key


def prune(store):
    """Drops the least recently used entries past VENDETTA_CRATE_CACHE_SIZE, at most every ten minutes."""
    mark = store / 'pruned'
    try:
        if time.time() - mark.stat().st_mtime < 600:
            return
    except OSError:
        pass
    with open(store / 'prune.lock', 'w') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            return
        mark.touch()
        cap = size(os.environ.get('VENDETTA_CRATE_CACHE_SIZE', '20G'))
        entries = []
        for entry in (store / 'e').iterdir():
            try:
                used = entry.joinpath('meta.json').stat().st_mtime
                total = sum(f.stat().st_blocks * 512 for f in entry.iterdir())
            except OSError:
                continue
            entries.append((used, total, entry))
        total = sum(e[1] for e in entries)
        for _, bytes_, entry in sorted(entries):
            if total <= cap:
                break
            shutil.rmtree(entry, ignore_errors=True)
            total -= bytes_
        for tmp in (store / 'tmp').iterdir():
            if time.time() - tmp.stat().st_mtime > 3600:
                shutil.rmtree(tmp, ignore_errors=True)


def size(text):
    units = {'K': 1 << 10, 'M': 1 << 20, 'G': 1 << 30, 'T': 1 << 40}
    text = text.strip().upper()
    return int(float(text[:-1]) * units[text[-1]]) if text[-1:] in units else int(text)


def turn_back(outdir, real, fixed):
    """Cargo reads the dep-info into its fingerprints: there the files are at their real paths."""
    pattern = re.compile(re.escape(fixed) + r'(?=[/:]|$)', re.M)
    for name in os.listdir(outdir):
        if name.endswith('.d'):
            path = os.path.join(outdir, name)
            try:
                text = Path(path).read_text()
            except (OSError, UnicodeDecodeError):
                continue
            if fixed in text:
                Path(path).write_text(pattern.sub(real, text))


def main(argv):
    fixed = os.environ.get('VENDETTA_FIXED_ROOT') or os.path.join(
        os.environ.get('XDG_CACHE_HOME') or os.path.expanduser('~/.cache'), 'vendetta/checkout')
    real = os.getcwd()
    if (fixed == '0' or not os.access(os.path.join(real, 'tests/fixtures/rustc-wrapper'), os.X_OK)
            or not os.path.isfile(os.path.join(real, 'Cargo.lock')) or not shutil.which('bwrap')):
        os.execvp(argv[0], argv)
    os.makedirs(fixed, exist_ok=True)
    args, moved = [], []
    for arg in argv[1:]:
        arg = mapped(arg, real, fixed)
        # Arguments in a file (cargo's fallback for a long command line).
        if arg.startswith('@') and os.path.isfile(arg[1:]):
            fd, name = tempfile.mkstemp()
            with os.fdopen(fd, 'w') as f:
                f.write(Path(arg[1:]).read_text().replace(real + '/', fixed + '/'))
            moved.append(name)
            arg = '@' + name
        args.append(arg)
    outdir = out_dir(args)
    outdir = unmapped(outdir, real, fixed) if outdir else None
    command = ['bwrap', '--dev-bind', '/', '/', '--bind', real, fixed, '--chdir', fixed, '--die-with-parent',
               '--', argv[0], *args]
    store = None
    if os.environ.get('VENDETTA_CRATE_CACHE', '1') != '0' and outdir and emits(args) == {'dep-info', 'metadata'}:
        store = Path(os.environ.get('VENDETTA_CRATE_CACHE_DIR') or os.path.join(
            os.environ.get('XDG_CACHE_HOME') or os.path.expanduser('~/.cache'), 'vendetta/crate-cache'))
        try:
            for sub in ('c', 'e', 'm', 'tmp'):
                (store / sub).mkdir(parents=True, exist_ok=True)
            start = time.monotonic()
            first = first_key(store, argv[0], args, real, fixed)
            meta = restore(store, first, real, fixed, outdir)
        except (OSError, ValueError, subprocess.SubprocessError):
            store = None
        else:
            if meta:
                for name in moved:
                    os.unlink(name)
                log(store, crate=crate(args), hit=True, seconds=round(time.monotonic() - start, 3),
                    saved=meta['seconds'], cwd=real)
                return 0
    start = time.monotonic()
    if store is None:
        code = subprocess.run(command).returncode
        captured = ''
    else:
        child = subprocess.Popen(command, stderr=subprocess.PIPE)
        chunks = []
        for line in child.stderr:
            sys.stderr.buffer.write(line)
            sys.stderr.buffer.flush()
            chunks.append(line)
        code = child.wait()
        captured = b''.join(chunks).decode(errors='surrogateescape')
    seconds = time.monotonic() - start
    for name in moved:
        os.unlink(name)
    if outdir and os.path.isdir(outdir):
        turn_back(outdir, real, fixed)
    if store is not None and code == 0:
        try:
            text = captured.replace(fixed, FIXED).replace(real, ROOT)
            key = keep(store, first, args, real, outdir, text, seconds)
            log(store, crate=crate(args), hit=False, seconds=round(seconds, 3), kept=bool(key), cwd=real)
            prune(store)
        except (OSError, ValueError, UnicodeError):
            pass
    return code


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
