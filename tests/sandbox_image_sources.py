#!/usr/bin/env python3
"""Every local path dependency of a binary built in integrations/sandbox/Dockerfile is covered by
both integrations/sandbox/sources.sh and .github/workflows/sandbox-image.yml's `on.push.paths`,
and the two path lists stay in sync. Builds nothing.

Usage: python3 tests/sandbox_image_sources.py
"""

import json
import re
import shlex
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DOCKERFILE = ROOT / 'integrations/sandbox/Dockerfile'
SOURCES_SH = ROOT / 'integrations/sandbox/sources.sh'
WORKFLOW = ROOT / '.github/workflows/sandbox-image.yml'
WORKFLOW_SELF = '.github/workflows/sandbox-image.yml'
COMPILED_TARGET_KINDS = {'lib', 'rlib', 'dylib', 'cdylib', 'staticlib', 'proc-macro', 'bin', 'custom-build'}


def dockerfile_packages(text):
    """Package names passed via `-p` / `--package` to `cargo build` in the `AS build` stage."""
    stages = re.split(r'(?m)^FROM\s+', text)
    build_stage = None
    for stage in stages[1:]:
        first_line = stage.splitlines()[0].strip()
        if re.search(r'\bAS\s+build\b', first_line, re.IGNORECASE):
            build_stage = stage
            break
    if build_stage is None:
        raise ValueError('integrations/sandbox/Dockerfile has no `AS build` stage')

    lines = [line for line in build_stage.splitlines() if not line.lstrip().startswith('#')]
    joined = re.sub(r'\\\n', ' ', '\n'.join(lines))
    tokens = shlex.split(joined)
    packages = []
    i = 0
    while i < len(tokens):
        tok = tokens[i]
        if tok in ('-p', '--package') and i + 1 < len(tokens):
            packages.append(tokens[i + 1])
            i += 2
        elif tok.startswith('--package='):
            packages.append(tok.split('=', 1)[1])
            i += 1
        else:
            i += 1
    if 'vendetta' not in packages:
        raise ValueError(f'Dockerfile build stage does not build vendetta: {packages}')
    return packages


def local_dep_paths(packages, root=ROOT):
    """Transitive normal + build local path dependencies of `packages`, via `cargo metadata`."""
    raw = subprocess.check_output(
        ['cargo', 'metadata', '--format-version', '1', '--locked'],
        cwd=root,
        text=True,
    )
    meta = json.loads(raw)
    pkgs = {p['id']: p for p in meta['packages']}
    local_by_name = {p['name']: p for p in meta['packages'] if p['source'] is None}
    resolve = {node['id']: node for node in meta['resolve']['nodes']}

    missing = [name for name in packages if name not in local_by_name]
    if missing:
        raise ValueError(f'Dockerfile build stage names unknown local packages: {missing}')

    seen = set()
    stack = [local_by_name[name]['id'] for name in packages]
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in resolve[pid]['deps']:
            kinds = [dk['kind'] for dk in dep.get('dep_kinds', [])]
            if kinds and all(kind == 'dev' for kind in kinds):
                continue
            stack.append(dep['pkg'])

    required = set()
    for pid in seen:
        pkg = pkgs[pid]
        if pkg['source'] is not None:
            continue
        name = pkg['name']
        manifest_rel = Path(pkg['manifest_path']).resolve().relative_to(root.resolve())
        pkg_dir = manifest_rel.parent.as_posix()
        if pkg_dir == '.':
            required.add((name, 'Cargo.toml'))
            required.add((name, 'Cargo.lock'))
        else:
            required.add((name, pkg_dir))
        for target in pkg.get('targets', []):
            if not (set(target.get('kind', [])) & COMPILED_TARGET_KINDS):
                continue
            src_rel = Path(target['src_path']).resolve().relative_to(root.resolve()).as_posix()
            if pkg_dir == '.' or not is_covered(src_rel, (pkg_dir,)):
                required.add((name, src_rel))
    return sorted(required, key=lambda item: (item[1], item[0]))


def parse_sources_sh(text):
    """Paths listed in `for path in ...; do` of integrations/sandbox/sources.sh."""
    lines = [line for line in text.splitlines() if not line.lstrip().startswith('#')]
    body = '\n'.join(lines)
    match = re.search(r'\bfor\s+path\s+in\s+(.*?);\s*do\b', body, re.S)
    if not match:
        raise ValueError('integrations/sandbox/sources.sh has no `for path in ...; do` loop')
    return [word for word in match.group(1).split() if word != '\\']


def parse_workflow_paths(text):
    """Entries under `on.push.paths` in .github/workflows/sandbox-image.yml."""
    lines = text.splitlines()
    # Walk YAML blocks by indentation: on -> push -> paths.
    scope = []
    paths_indent = None
    entries = []
    for raw_line in lines:
        stripped = raw_line.split('#', 1)[0].rstrip()
        if not stripped.strip():
            continue
        indent = len(stripped) - len(stripped.lstrip(' '))
        content = stripped.lstrip(' ')
        if paths_indent is not None:
            if indent <= paths_indent:
                break
            if content.startswith('- '):
                item = content[2:].strip().strip("'\"")
                entries.append(item)
            continue
        while scope and indent <= scope[-1][0]:
            scope.pop()
        if ':' in content and not content.startswith('- '):
            key = content.split(':', 1)[0].strip()
            scope.append((indent, key))
            if [k for _, k in scope] == ['on', 'push', 'paths']:
                paths_indent = indent
    if paths_indent is None or not entries:
        raise ValueError('.github/workflows/sandbox-image.yml has no `on.push.paths` list')
    return entries


def is_covered(rel_path, listed_paths):
    """Whether `rel_path` equals or lies inside any path in `listed_paths`."""
    return any(rel_path == entry or rel_path.startswith(f'{entry}/') for entry in listed_paths)


def duplicates(items):
    seen, dupes = set(), []
    for item in items:
        if item in seen and item not in dupes:
            dupes.append(item)
        seen.add(item)
    return dupes


def validate(source_paths, workflow_entries, required_paths, root=ROOT):
    """Returns a list of error strings; empty means sources.sh and workflow are complete and synced."""
    errors = []

    if dupes := duplicates(source_paths):
        errors.append(f'integrations/sandbox/sources.sh lists duplicate paths: {dupes}')
    if dupes := duplicates(workflow_entries):
        errors.append(f'.github/workflows/sandbox-image.yml lists duplicate paths: {dupes}')

    for path in source_paths:
        if not (root / path).exists():
            errors.append(f'integrations/sandbox/sources.sh lists missing path: {path}')

    if WORKFLOW_SELF not in workflow_entries:
        errors.append(f'.github/workflows/sandbox-image.yml `on.push.paths` misses {WORKFLOW_SELF}')

    workflow_paths = []
    for entry in workflow_entries:
        if entry == WORKFLOW_SELF:
            continue
        if entry.endswith('/**'):
            base = entry[:-3]
            if not (root / base).is_dir():
                errors.append(
                    f'.github/workflows/sandbox-image.yml path `{entry}` uses `/**` but `{base}` is not a directory'
                )
            workflow_paths.append(base)
        else:
            if (root / entry).is_dir():
                errors.append(
                    f'.github/workflows/sandbox-image.yml path `{entry}` is a directory and must end with `/**`'
                )
            elif not (root / entry).exists():
                errors.append(f'.github/workflows/sandbox-image.yml lists missing path: {entry}')
            workflow_paths.append(entry)

    source_set = set(source_paths)
    workflow_set = set(workflow_paths)
    for path in sorted(source_set - workflow_set):
        errors.append(
            f'path `{path}` is in integrations/sandbox/sources.sh but missing from .github/workflows/sandbox-image.yml'
        )
    for path in sorted(workflow_set - source_set):
        errors.append(
            f'path `{path}` is in .github/workflows/sandbox-image.yml but missing from integrations/sandbox/sources.sh'
        )

    for pkg_name, rel_path in required_paths:
        if not is_covered(rel_path, source_set):
            errors.append(
                f'local dependency `{rel_path}` ({pkg_name}) is missing from integrations/sandbox/sources.sh'
            )
        if not is_covered(rel_path, workflow_set):
            errors.append(
                f'local dependency `{rel_path}` ({pkg_name}) is missing from .github/workflows/sandbox-image.yml'
            )

    for build_file in ('integrations/sandbox/Dockerfile', 'integrations/sandbox/entrypoint.sh', 'integrations/sandbox/sources.sh'):
        if not is_covered(build_file, source_set):
            errors.append(f'image build file `{build_file}` is missing from integrations/sandbox/sources.sh')
        if not is_covered(build_file, workflow_set):
            errors.append(f'image build file `{build_file}` is missing from .github/workflows/sandbox-image.yml')

    return errors


def self_test(source_paths, workflow_entries, required_paths, root=ROOT):
    """Verify validate() rejects missing dependencies, list drift, and malformed directory globs."""
    cases = [
        (
            'missing dep in sources.sh',
            [p for p in source_paths if p != 'plugins/tools'],
            workflow_entries,
            required_paths,
            'plugins/tools',
        ),
        (
            'missing dep in workflow',
            source_paths,
            [e for e in workflow_entries if e != 'plugins/tools/**'],
            required_paths,
            'plugins/tools',
        ),
        (
            'extra path only in sources.sh',
            [*source_paths, 'README.md'],
            workflow_entries,
            required_paths,
            'README.md',
        ),
        (
            'extra path only in workflow',
            source_paths,
            [*workflow_entries, 'README.md'],
            required_paths,
            'README.md',
        ),
        (
            'directory without /** in workflow',
            source_paths,
            ['plugins/tools' if e == 'plugins/tools/**' else e for e in workflow_entries],
            required_paths,
            'must end with `/**`',
        ),
        (
            'new local path dependency missing from both lists',
            source_paths,
            workflow_entries,
            [*required_paths, ('vendetta-extra', 'plugins/extra')],
            'plugins/extra',
        ),
    ]
    for label, s_paths, w_entries, req, needle in cases:
        errs = validate(s_paths, w_entries, req, root=root)
        if not any(needle in err for err in errs):
            raise AssertionError(f'self-test `{label}` expected error containing {needle!r}, got {errs}')


def main():
    packages = dockerfile_packages(DOCKERFILE.read_text())
    required = local_dep_paths(packages, root=ROOT)
    source_paths = parse_sources_sh(SOURCES_SH.read_text())
    workflow_entries = parse_workflow_paths(WORKFLOW.read_text())

    errors = validate(source_paths, workflow_entries, required, root=ROOT)
    if errors:
        for err in errors:
            print(f'FAIL: {err}', file=sys.stderr)
        return 1

    self_test(source_paths, workflow_entries, required, root=ROOT)
    print(
        f'sandbox_image_sources: ok ({len(packages)} image packages, '
        f'{len(required)} local paths covered by {len(source_paths)} synced entries)'
    )
    return 0


if __name__ == '__main__':
    sys.exit(main())
