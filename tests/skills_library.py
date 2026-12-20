#!/usr/bin/env python3
"""The owner's skill library through an owned worker with no coordinator, on
owned folders and local repositories.

Checks: the built-in skills are always listed and cannot be removed; review
prints a source whole and installs nothing; install pins the commit reviewed
and is refused when the source moved, without --yes or a terminal, and to a
caller that is not the owner; a flagged file installs only confirmed by its
path and SHA-256; the skill reaches the host target's folder in Claude's
plugin layout as a read-only copy, and an update swaps it and removes the
old copy; a live folder is read as it changes; remove takes it away.

Usage, after cargo build --profile itest --locked: tests/skills_library.py
"""
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from fixtures import build, waiting  # noqa: E402
import owned_worker  # noqa: E402

BINARY = build.BIN / 'vendetta'
BUILT_IN = ['vendetta', 'vendetta-alerts', 'vendetta-pages', 'vendetta-teams']


def wait_for(predicate, description, timeout=30):
    return waiting.wait(predicate, description, timeout, every=.1)


def git(folder, *args):
    return subprocess.run(['git', '-C', str(folder), *args], check=True, capture_output=True, text=True,
                          env={**os.environ, 'GIT_AUTHOR_NAME': 't', 'GIT_AUTHOR_EMAIL': 't@t',
                               'GIT_COMMITTER_NAME': 't', 'GIT_COMMITTER_EMAIL': 't@t'}).stdout


def skill(folder, name, text):
    (folder / name).mkdir(parents=True, exist_ok=True)
    (folder / name / 'SKILL.md').write_text(f'---\nname: {name}\ndescription: {name} skill\n---\n{text}\n')


def main():
    assert BINARY.exists(), 'Build first: cargo build --profile itest --locked'
    with tempfile.TemporaryDirectory(prefix='vt-skills-', dir='/tmp') as temporary:
        root = Path(temporary)
        env = {key: value for key, value in os.environ.items() if not key.startswith(('TMUX', 'VENDETTA'))}
        for variable in ('XDG_STATE_HOME', 'XDG_CONFIG_HOME', 'XDG_CACHE_HOME', 'XDG_DATA_HOME', 'XDG_RUNTIME_DIR'):
            directory = root / variable.lower()
            directory.mkdir(mode=0o700)
            env[variable] = str(directory)
        env['VENDETTA_TEST_SHARE_REREAD_MS'] = '200'
        env['VENDETTA_TEST_TOOLS_REPORT_MS'] = '200'
        config = Path(env['XDG_CONFIG_HOME']) / 'vendetta/config.toml'
        config.parent.mkdir()
        config.write_text('[plugins.tools]\n')
        shared = Path(env['XDG_STATE_HOME']) / 'vendetta/tools/host/shared'

        repo = root / 'repo'
        skill(repo / 'skills', 'pass', 'v1')
        skill(repo / 'skills', 'other', 'other')
        git(repo, 'init', '-q', '-b', 'main')
        git(repo, 'add', '.')
        git(repo, 'commit', '-q', '-m', 'first')
        first = git(repo, 'rev-parse', 'HEAD').strip()
        source = f'{repo}//skills'

        def vendetta(*args, check=True):
            ran = subprocess.run([str(BINARY), '--config', str(config), *args], env=env, capture_output=True,
                                 text=True, stdin=subprocess.DEVNULL, timeout=180)
            assert not check or ran.returncode == 0, (args, ran.stdout, ran.stderr)
            return ran

        def listed():
            return {row['name']: row for row in json.loads(vendetta('skill', 'list', '--json').stdout)['skills']}

        socket = root / 'tmux.sock'
        log = root / 'worker.log'
        with owned_worker.worker(BINARY, socket, config, env, log):
            control = owned_worker.Control(env)

            # The built-ins are there, and Vendetta's.
            wait_for(lambda: sorted(listed()) == BUILT_IN, 'the built-in skills are listed')
            assert all(row['builtin'] for row in listed().values())
            refused = vendetta('skill', 'remove', 'vendetta', '--yes', check=False)
            assert refused.returncode != 0 and 'built in' in refused.stderr, refused.stderr
            wait_for(lambda: all((shared / 'skills' / name / 'SKILL.md').is_file() for name in BUILT_IN),
                     'the built-in skills reach the host folder')
            assert (shared / '.claude-plugin/plugin.json').is_file()

            # Review prints the source whole and installs nothing.
            review = json.loads(vendetta('skill', 'review', source, '--json').stdout)
            assert review['commit'] == first, review
            assert [skill['name'] for skill in review['skills']] == ['other', 'pass'], review
            assert 'v1' in vendetta('skill', 'review', source).stdout
            assert 'pass' not in listed()

            # Install: a yes is needed, the owner alone decides, and the commit is the one seen.
            refused = vendetta('skill', 'install', source, '--skill', 'pass', check=False)
            assert refused.returncode != 0 and '--yes' in refused.stderr, refused.stderr
            frame = owned_worker.call_without_terminal(
                env, 'skill_install', {'source': source, 'commit': first, 'names': ['pass']})
            assert 'owner' in json.dumps(frame.get('error')), frame
            stale = control.call('skill_install', {'source': source, 'commit': '0' * 40, 'names': ['pass']},
                                 error=True, timeout=180)
            assert 'changed' in json.dumps(stale), stale
            assert 'pass' not in listed()
            vendetta('skill', 'install', source, '--skill', 'pass', '--yes')
            row = listed()['pass']
            assert row['commit'] == first and row['source'] == source, row
            copy = shared / 'skills/pass'
            wait_for(lambda: (copy / 'SKILL.md').is_file() and 'v1' in (copy / 'SKILL.md').read_text(),
                     'the skill reaches the host folder')
            assert stat.S_IMODE((copy / 'SKILL.md').stat().st_mode) == 0o444
            assert (copy.resolve().parent).name == 'store', copy.resolve()
            again = vendetta('skill', 'install', source, '--skill', 'pass', '--yes', check=False)
            assert again.returncode != 0 and 'already' in again.stderr, again.stderr

            # Update: the diff is shown, the old copy goes.
            old_copy = copy.resolve()
            skill(repo / 'skills', 'pass', 'v2')
            git(repo, 'commit', '-qam', 'second')
            second = git(repo, 'rev-parse', 'HEAD').strip()
            shown = vendetta('skill', 'update', 'pass', '--check').stdout
            assert 'changed' in shown and second in shown, shown
            vendetta('skill', 'update', 'pass', '--yes')
            assert listed()['pass']['commit'] == second
            wait_for(lambda: 'v2' in (copy / 'SKILL.md').read_text() and not old_copy.exists(),
                     'the update swaps the copy and removes the old one')

            # A flagged file installs only confirmed by its path and digest.
            skill(repo / 'skills', 'keyed', 'has a key')
            (repo / 'skills/keyed/.env').write_text('A=1\n')
            git(repo, 'add', '.')
            git(repo, 'commit', '-qm', 'keyed')
            flagged = vendetta('skill', 'install', source, '--skill', 'keyed', '--yes', check=False)
            assert flagged.returncode != 0 and '--confirm PATH:SHA256' in flagged.stderr, flagged.stderr
            digest = [file['sha256'] for skill_ in json.loads(vendetta('skill', 'review', source, '--json').stdout)['skills']
                      if skill_['name'] == 'keyed' for file in skill_['files'] if file['path'] == '.env'][0]
            vendetta('skill', 'install', source, '--skill', 'keyed', '--yes', '--confirm', f'.env:{digest}')
            assert 'keyed' in listed()

            # A live folder is read as it changes.
            mine = root / 'mine'
            skill(root, 'mine', 'live one')
            vendetta('skill', 'install', str(mine), '--live', '--yes')
            live = shared / 'skills/mine/SKILL.md'
            wait_for(lambda: live.is_file() and 'live one' in live.read_text(), 'the live skill is delivered')
            skill(root, 'mine', 'live two')
            wait_for(lambda: 'live two' in live.read_text(), 'a change to the live folder is delivered')

            # Import copies a folder of a harness into the library once and checks it; a
            # folder outside the harnesses' skills folders (a repository checkout a link
            # points at) is never removed, and a request to is refused whole.
            taken = root / 'taken'
            skill(taken, 'imported', 'taken from a harness')
            refused = control.call(
                'skill_import', {'skills': [{'name': 'imported', 'folder': str(taken / 'imported'),
                                             'remove_real': True}]}, error=True, timeout=180)
            assert 'outside' in json.dumps(refused), refused
            assert 'imported' not in listed()
            done = control.call('skill_import', {'skills': [{'name': 'imported', 'folder': str(taken / 'imported')}]},
                                timeout=180)
            assert [row['name'] for row in done['installed']] == ['imported'] and done['removed'] == [], done
            assert (taken / 'imported/SKILL.md').is_file()
            wait_for(lambda: (shared / 'skills/imported/SKILL.md').is_file()
                     and 'taken from a harness' in (shared / 'skills/imported/SKILL.md').read_text(),
                     'the imported skill is delivered')
            twice = control.call('skill_import', {'skills': [{'name': 'imported', 'folder': str(taken / 'imported')}]},
                                 error=True, timeout=180)
            assert 'already' in json.dumps(twice), twice

            # Remove takes it from the library and the folder.
            vendetta('skill', 'remove', 'pass', '--yes')
            wait_for(lambda: not copy.exists() and 'pass' not in listed(), 'the removed skill is gone')
            assert not list((shared / 'store').glob('*/SKILL.md')) or all(
                'v2' not in path.read_text() for path in (shared / 'store').glob('*/SKILL.md')
                if 'pass skill' in path.read_text())
    print('PASS skills library')


if __name__ == '__main__':
    main()
