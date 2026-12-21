#!/usr/bin/env python3
"""An owned worker never starts on a harness plugin binary that does not keep its tools under
the check's own VENDETTA_TEST_HARNESS_HOME: one built before the hook (no `tools-home`) or
answering another home is refused, naming it and saying to rebuild the itest binaries.

Stand-in scripts take the place of the binaries; no worker starts. Usage: tests/own_folders_stale.py
"""
import os
from pathlib import Path
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent / 'fixtures'))
import own_folders  # noqa: E402


def script(folder, name, body):
    path = folder / name
    path.write_text('#!/bin/sh\n' + body + '\n')
    path.chmod(0o755)


def main():
    with tempfile.TemporaryDirectory(prefix='vt-stale-', dir='/tmp') as temporary:
        root = Path(temporary)
        home = root / 'home'
        home.mkdir()
        env = {**os.environ, 'VENDETTA_TEST_HARNESS_HOME': str(home)}
        binaries = root / 'bin'
        binaries.mkdir()
        # Keeps its tools under the test's home.
        script(binaries, 'vendetta-harness-good', 'echo "$VENDETTA_TEST_HARNESS_HOME/.good"')
        # Built before the hook: the SDK's run refuses the command.
        script(binaries, 'vendetta-harness-old', 'echo "Unknown command tools-home" >&2; exit 1')
        # Answers the user's home whatever the test says.
        script(binaries, 'vendetta-harness-wrong', 'echo /home/someone/.claude')
        (binaries / 'vendetta-harness-good.d').write_text('not a binary')
        assert own_folders.stale_binaries(env, binaries) == ['vendetta-harness-old', 'vendetta-harness-wrong'], \
            own_folders.stale_binaries(env, binaries)
        try:
            own_folders.refuse_stale_binaries(env, binaries)
        except SystemExit as refused:
            text = str(refused)
            assert 'vendetta-harness-old' in text and 'vendetta-harness-wrong' in text, text
            assert 'rebuild the itest binaries' in text, text
            assert 'vendetta-harness-good' not in text, text
        else:
            raise AssertionError('a stale binary was not refused')
        (binaries / 'vendetta-harness-old').unlink()
        (binaries / 'vendetta-harness-wrong').unlink()
        own_folders.refuse_stale_binaries(env, binaries)
    # `--real` and the sandbox image's binaries: a check that keeps the real folders still gets a
    # home of its own and the stale check, on every folder.
    with tempfile.TemporaryDirectory(prefix='vt-stale-', dir='/tmp') as temporary:
        root = Path(temporary)
        for name in ('itest', 'sandbox/bin'):
            (root / name).mkdir(parents=True)
        script(root / 'sandbox/bin', 'vendetta-harness-old', 'exit 1')
        os.environ['VENDETTA_TEST_BIN'] = str(root / 'itest')
        os.environ['VENDETTA_SANDBOX_BIN'] = str(root / 'sandbox/bin')
        assert own_folders.binary_folders() == [root / 'itest', root / 'sandbox/bin'], own_folders.binary_folders()
        saw = root / 'saw'
        try:
            own_folders.main(['--real', 'true'])
        except SystemExit as refused:
            assert 'vendetta-harness-old' in str(refused), refused
        else:
            raise AssertionError('a stale sandbox binary was not refused under --real')
        (root / 'sandbox/bin/vendetta-harness-old').unlink()
        assert own_folders.main(['--real', sys.executable, '-c',
                                 f"import os; open({str(saw)!r}, 'w').write(os.environ['VENDETTA_TEST_HARNESS_HOME'])"]) == 0
        assert saw.read_text().startswith('/tmp/vt-h-'), saw.read_text()
        assert not Path(saw.read_text()).exists(), 'the check\'s home was left behind'
        # A check that changes a harness config of the (fake) real home fails, whatever its own code.
        fake = root / 'fake-home'
        (fake / '.claude').mkdir(parents=True)
        os.environ['HOME'] = str(fake)
        assert own_folders.main(['--real', 'true']) == 0
        code = own_folders.main(['--real', sys.executable, '-c',
                                 f"open({str(fake / '.claude/settings.json')!r}, 'w').write('{{\"a\": 1}}')"])
        assert code == 1, code
        # An exception ends the check without its report: the change is named all the same.
        settings = fake / '.claude/settings.json'
        settings.unlink()
        real_sample = own_folders.sample

        def cut(*arguments):
            if settings.exists():
                raise RuntimeError('cut short')
            real_sample(*arguments)

        own_folders.sample = cut
        try:
            own_folders.main(['--real', sys.executable, '-c',
                              f"import time; open({str(settings)!r}, 'w').write('{{\"a\": 1}}'); time.sleep(5)"])
        except RuntimeError:
            pass
        else:
            raise AssertionError('the check was not cut short')
        finally:
            own_folders.sample = real_sample
    print('PASS an owned worker is refused a harness binary without the tools-home hook')


if __name__ == '__main__':
    main()
