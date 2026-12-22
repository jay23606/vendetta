#!/usr/bin/env python3
"""This repository's development hooks, one checker for every harness.

  check.py pre-tool        a PreToolUse hook's JSON on stdin (Claude, Codex): refuses a
                           build or test command run outside tests/slot, and a removal
                           Claude would stop to ask the owner about
  check.py stop            a Stop hook's JSON on stdin: sends the turn back once when files
                           this session edited are left uncommitted
  check.py command         a shell command on stdin; prints {"refuse": REASON|null} (omp)
  check.py dirty CWD PATH...  the PATHs this session edited that are uncommitted under CWD;
                           prints {"notice": TEXT|null} (omp)

Any error of its own is silent: a hook never blocks for a bug here.
"""
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys

REFUSAL = ('Run it through tests/slot, which shares build slots between checkouts: '
           '`tests/slot cargo nextest run -p CRATE NAME`, `tests/slot cargo check -p CRATE`; '
           'an integration test `tests/slot --integration python3 tests/NAME.py`.')
REMOVAL = ('Claude Code stops to ask the owner about a removal it cannot follow, whatever the permission '
           'mode. Give it absolute, literal paths, guard a variable as `${NAME:?}`, or leave the files '
           'and use a new folder.')
KEYWORDS = {'if', 'then', 'elif', 'else', 'while', 'until', 'do', '{', '!'}
# Keep in step with COMMIT_NOTICE in crates/harness/src/native.rs.
COMMIT_NOTICE = 'Vendetta: uncommitted changes you made:'
CARGO_HEAVY = {'build', 'b', 'check', 'c', 'test', 't', 'nextest', 'clippy', 'run', 'r', 'bench', 'doc'}
EDIT_TOOLS = {'Write', 'Edit', 'MultiEdit', 'NotebookEdit'}
SEPARATORS = {';', '&', '&&', '|', '||', '|&', ';;', '(', ')'}
MAX_TRANSCRIPT = 256 * 1024 * 1024


def words(command):
    """Each step's words, heredoc bodies left out."""
    lines, body_end = [], None
    for line in command.split('\n'):
        if body_end is not None:
            if line.strip() == body_end:
                body_end = None
            continue
        lines.append(line)
        heredoc = re.search(r"(?<!<)<<(?!<)-?\s*['\"]?([A-Za-z_][A-Za-z0-9_]*)['\"]?", line)
        if heredoc:
            body_end = heredoc.group(1)
    for line in lines:
        lexer = shlex.shlex(line, posix=True, punctuation_chars=';&|()')
        lexer.whitespace_split = True
        lexer.commenters = '#'
        step = []
        for token in lexer:
            if token in SEPARATORS:
                if step:
                    yield step
                step = []
            else:
                step.append(token)
        if step:
            yield step


def program(step):
    """The step without what only wraps it: assignments, env, timeout, nice, exec."""
    step = list(step)
    while step:
        head = step[0]
        if re.fullmatch(r'[A-Za-z_][A-Za-z0-9_]*=.*', head) or head in ('exec', 'command', 'builtin'):
            step.pop(0)
        elif head == 'env':
            step.pop(0)
            while step and (step[0].startswith('-') or '=' in step[0]):
                step.pop(0)
        elif head in ('timeout', 'nice', 'ionice', 'stdbuf', 'time'):
            step.pop(0)
            while step and (step[0].startswith('-') or re.fullmatch(r'[0-9.]+[smhd]?', step[0])):
                flag = step.pop(0)
                if flag in ('-n', '-s', '-k', '-c', '--signal', '--kill-after') and step:
                    step.pop(0)
        else:
            break
    return step


def refused(command, depth=0):
    """Why `command` runs a build or test outside tests/slot, or None."""
    for step in words(command):
        step = program(step)
        if not step:
            continue
        name = step[0]
        if name.endswith('tests/slot') or name == 'slot':
            continue
        if name in ('bash', 'sh', 'zsh') and '-c' in step[1:-1] and depth < 2:
            inner = refused(step[step.index('-c') + 1], depth + 1)
            if inner:
                return inner
            continue
        rest = [word for word in step[1:] if not word.startswith('+')]
        base = os.path.basename(name)
        if base == 'cargo' and rest and rest[0] in CARGO_HEAVY:
            return f'`cargo {rest[0]}` ran outside tests/slot. ' + REFUSAL
        if base in ('python3', 'python') and rest:
            script = next((word for word in rest if not word.startswith('-')), '')
            if re.search(r'(^|/)tests/[^/]+\.py$', script) and not script.endswith('tests/run.py'):
                return f'`{script}` ran outside tests/slot. ' + REFUSAL
        if base == 'bun' and rest[:1] == ['test'] or base == 'bun' and rest[:2] in (['run', 'test'], ['run', 'e2e']):
            return f'`bun {" ".join(rest[:2])}` ran outside tests/slot. ' + REFUSAL
        if base in ('bunx', 'npx') and rest[:1] == ['playwright']:
            return f'`{base} playwright` ran outside tests/slot. ' + REFUSAL
        if re.search(r'(^|/)ios/scripts/(isim-[^/]*|kit-test)\.sh$', name):
            return f'`{name}` ran outside tests/slot. ' + REFUSAL
    return None


def script_steps(command):
    """Each step's words, a quote spanning lines and all, heredoc bodies left out. A quoted
    word starting with `#` hides the rest of its line; an apostrophe in a trailing comment, all."""
    lines, body_end = [], None
    for line in command.replace('\\\n', ' ').split('\n'):
        if body_end is not None:
            if line.strip() == body_end:
                body_end = None
            continue
        if not line.lstrip().startswith('#'):
            lines.append(line)
        heredoc = re.search(r"(?<!<)<<(?!<)-?\s*['\"]?([A-Za-z_][A-Za-z0-9_]*)['\"]?", line)
        if heredoc:
            body_end = heredoc.group(1)
    lexer = shlex.shlex('\n'.join(lines), posix=True, punctuation_chars=';&|()\n')
    lexer.whitespace = ' \t\r'
    lexer.whitespace_split = True
    lexer.commenters = ''
    step, comment = [], False
    for token in lexer:
        comment = (comment or token.startswith('#')) and '\n' not in token
        if comment:
            continue
        if token.strip(';&|()\n'):
            step.append(token)
        elif step:
            yield step
            step = []
    if step:
        yield step


def removed_paths(step):
    """An `rm` step's flags and paths, redirections left out."""
    flags, paths, step = [], [], step[1:]
    while step:
        word = step.pop(0)
        if re.match(r'\d*[<>]', word):
            if word.endswith(('<', '>')) and step:
                step.pop(0)
        else:
            (flags if word.startswith('-') else paths).append(word)
    return flags, paths


def unclear_removal(command, depth=0):
    """Why Claude would ask the owner about a removal in `command`, or None: a relative glob
    after a change of directory, or a recursive or globbed path that an empty variable
    would leave at the top of the disk."""
    moved, known = False, {}

    def expand(text):
        return re.sub(r'\$(?:\{(\w+)\}|(\w+))',
                      lambda found: known.get(found[1] or found[2]) or found[0], text)

    for step in script_steps(command):
        while step and step[0] in KEYWORDS:
            step = step[1:]
        for word in step:
            assigned = re.fullmatch(r'([A-Za-z_][A-Za-z0-9_]*)=(.*)', word, re.S)
            if assigned:
                name, value = assigned[1], expand(assigned[2])
                known[name] = None if re.search(r'[$`]', value) or not value else value
            elif word != 'export':
                break
        step = program(step)
        if not step:
            continue
        name = os.path.basename(step[0])
        if name in ('cd', 'pushd', 'popd'):
            moved = True
        elif name in ('bash', 'sh', 'zsh') and '-c' in step[1:-1] and depth < 2:
            inner = unclear_removal(step[step.index('-c') + 1], depth + 1)
            if inner:
                return inner
        elif name == 'rm':
            flags, paths = removed_paths(step)
            recursive = any(re.fullmatch(r'--recursive|-[A-Za-z]*[rR][A-Za-z]*', flag) for flag in flags)
            for written in paths:
                path = expand(written)
                globbed = bool(re.search(r'[*?\[]', re.sub(r'\$\{[^}]*\}', '', path)))
                if moved and globbed and not path.startswith(('/', '~', '$')):
                    return '`rm` of a relative glob after `cd`. ' + REMOVAL
                # A glob is asked about whatever the variable was set to in the command.
                path = written if globbed else path
                left = [part for part in re.sub(r'\$(?:\{[^}]*\}|\w+|\(.*\)|\$)?', '', path).split('/') if part]
                if (recursive or globbed) and ('`' in path or '$' in path and ':?' not in path
                                               and len(left) < (3 if globbed else 2)):
                    return '`rm` of a path held in a variable. ' + REMOVAL
    return None


def shell_command(tool_input):
    command = tool_input.get('command') if isinstance(tool_input, dict) else None
    if isinstance(command, list):
        return ' '.join(shlex.quote(str(part)) for part in command)
    return command if isinstance(command, str) else None


def edited_in_transcript(path):
    """The absolute paths a Claude or Codex transcript shows its session edited."""
    found = set()
    transcript = Path(path)
    if not transcript.is_file() or transcript.stat().st_size > MAX_TRANSCRIPT:
        return found
    with transcript.open(errors='replace') as lines:
        for line in lines:
            if 'file_path' not in line and 'notebook_path' not in line and '*** ' not in line:
                continue
            try:
                record = json.loads(line)
            except ValueError:
                continue
            # Claude: an assistant's tool_use of Write, Edit, MultiEdit, NotebookEdit.
            content = (record.get('message') or {}).get('content')
            if record.get('type') == 'assistant' and isinstance(content, list):
                for block in content:
                    if isinstance(block, dict) and block.get('type') == 'tool_use' \
                            and block.get('name') in EDIT_TOOLS:
                        named = (block.get('input') or {})
                        target = named.get('file_path') or named.get('notebook_path')
                        if isinstance(target, str) and target.startswith('/'):
                            found.add(target)
            # Codex: apply_patch's file headers, relative to its working folder.
            payload = record.get('payload') or {}
            patch = payload.get('input') or payload.get('arguments')
            if isinstance(patch, str) and '*** Begin Patch' in patch:
                cwd = (record.get('payload') or {}).get('cwd') or ''
                for header in re.findall(r'^\*\*\* (?:Add|Update) File: (.+)$|^\*\*\* Move to: (.+)$',
                                         patch, re.M):
                    target = (header[0] or header[1]).strip()
                    found.add(target if target.startswith('/') else os.path.join(cwd, target))
    return found


def dirty_notice(cwd, edited):
    """The notice naming the files of `edited` left uncommitted under `cwd`, or None."""
    git = ['git', '-C', cwd]
    top = subprocess.run([*git, 'rev-parse', '--show-toplevel'], capture_output=True, text=True,
                         timeout=10)
    if top.returncode != 0:
        return None
    top = top.stdout.strip()
    state = subprocess.run([*git, 'rev-parse', '--git-path', 'MERGE_HEAD'], capture_output=True,
                           text=True, timeout=10).stdout.strip()
    git_dir = Path(state).parent if state else None
    if git_dir and not git_dir.is_absolute():
        git_dir = Path(cwd) / git_dir
    if git_dir and any((git_dir / name).exists() for name in
                       ('MERGE_HEAD', 'CHERRY_PICK_HEAD', 'REVERT_HEAD', 'rebase-merge', 'rebase-apply')):
        return None
    status = subprocess.run(['git', '-C', top, 'status', '--porcelain=v1', '-z', '--untracked-files=no'],
                            capture_output=True, text=True, timeout=10)
    if status.returncode != 0:
        return None
    dirty = set()
    entries = status.stdout.split('\0')
    index = 0
    while index < len(entries):
        entry = entries[index]
        index += 1
        if len(entry) < 4:
            continue
        dirty.add(os.path.realpath(os.path.join(top, entry[3:])))
        if entry[0] in 'RC':
            index += 1
    mine = sorted(os.path.relpath(path, top) for path in
                  {os.path.realpath(path) for path in edited} & dirty)
    if not mine:
        return None
    shown = ', '.join(mine[:20]) + (f', and {len(mine) - 20} more' if len(mine) > 20 else '')
    return (f'{COMMIT_NOTICE} {shown}. Commit them (`git -C {top} add …` then `git -C {top} commit`), '
            'or say in your reply why they stay uncommitted, such as waiting on an answer. '
            'Leave others\' edits alone.')


def main():
    action = sys.argv[1] if len(sys.argv) > 1 else ''
    if action == 'pre-tool':
        hook = json.load(sys.stdin)
        command = shell_command(hook.get('tool_input'))
        if not command:
            return
        reason = None
        for check in (unclear_removal,) if os.environ.get('VENDETTA_IN_SLICE') else (refused, unclear_removal):
            try:
                reason = reason or check(command)
            except ValueError:  # quotes it can't follow
                pass
        if reason:
            print(json.dumps({'hookSpecificOutput': {
                'hookEventName': 'PreToolUse', 'permissionDecision': 'deny',
                'permissionDecisionReason': reason}}))
    elif action == 'command':
        print(json.dumps({'refuse': None if os.environ.get('VENDETTA_IN_SLICE')
                          else refused(sys.stdin.read())}))
    elif action == 'stop':
        hook = json.load(sys.stdin)
        if hook.get('stop_hook_active'):
            return
        cwd = hook.get('cwd') or os.getcwd()
        notice = dirty_notice(cwd, edited_in_transcript(hook.get('transcript_path') or ''))
        if notice:
            print(json.dumps({'decision': 'block', 'reason': notice}))
    elif action == 'dirty':
        cwd, edited = sys.argv[2], sys.argv[3:]
        print(json.dumps({'notice': dirty_notice(cwd, edited)}))


if __name__ == '__main__':
    try:
        main()
    except Exception:  # noqa: BLE001 - a hook never blocks for its own error
        pass
