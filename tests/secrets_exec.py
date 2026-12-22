#!/usr/bin/env python3
"""`vendetta secret exec` and `save` as agents run them, on an owned worker
with the stand-in password manager (tests/stand_in_secrets.py) and a Codex
stand-in, `a1`, in project `alpha`.

Checks: `request` asks for a grant ahead without any value; `--env`, `--stdin`,
and `--file` hand the command its value and no
argv holds it; the command's output has each value, split across writes or
in base64, replaced by `[secret]`, and its exit status comes back; `--file`'s
folder and file are private and gone when the command ends, and the worker
sweeps one a killed CLI left, never following a link; an undecided call exits 75 with the request id
and `--request` picks the decision up, only while its grant stands (a once grant
used, or a revoked one, runs nothing); a denied one runs nothing; `save` puts
a value from stdin or `--from` into a vault without it reaching the agent,
minting once and only when the save will be taken: a vault that is missing,
unseen, read-only, locked, or named alike in two providers, a bad title, and an
undecided or denied card each run no command and say why; a vault whose name no
reference can hold is named by its id, or refused as early; a save that fails
after the command keeps the value in the worker for `--request`, also when the
worker restarts meanwhile, and prints no more than its code of what a provider
said; `save` asks the owner unless `save_vaults` names the vault, and the owner
may pick another vault; `ask` hands a value the owner typed on the
agent's card to one command, once, and an agent's `confirm` with nothing pending asks
nothing; the owner's own exec needs no card;
a script's is refused; `--github-app` signs with an App's key to mint an
installation token from (a stand-in for) GitHub's API, and only that token,
redacted, reaches the command; and no value is kept anywhere.

Usage: tests/secrets_exec.py
"""
import base64
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import threading
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import owned_worker  # noqa: E402
import secrets_world  # noqa: E402
from secrets_world import BINARY, sha, start_time, wait  # noqa: E402
import stand_in_secrets as fake  # noqa: E402
import teams  # noqa: E402

# Runs its arguments as a process that goes by an agent's name, and reports to no worker.
UNLISTED = ('import ctypes, subprocess, sys; ctypes.CDLL(None).prctl(15, b"codex", 0, 0, 0); '
            'sys.exit(subprocess.run(sys.argv[1:]).returncode)')
GITHUB = 'test://Agents/GitHub PAT'
SLASH = 'test://Agents/CI%2FCD'
NPM = 'test://Agents/npm/token'
KUBE = 'test://Agents/k8s/config'
CLOUDFLARE = 'test://Agents/Cloudflare deploy'
SAVED = 'vt-fixture-saved-Nb6Tx1Kw8Pz3Rd5Q'
PICKED = 'vt-fixture-picked-Ue2Hm9Ls4Wc7Jy0V'
MINTED = 'vt-fixture-minted-Vg5Cq0Xn3Bt8Ma6K'
MINTED_TWICE = 'vt-fixture-minted-once-Sd8Fh2Jk5Lq1'
KEPT = 'vt-fixture-kept-Lm3Xd7Gu9Sa2Fj6R'
RESTARTED = 'vt-fixture-restarted-Ce8Vb4Ni0Hy5'
HELD = 'vt-fixture-held-Tq7Og1Zw6Dk3Up9S'
PIPED = 'vt-fixture-piped-Jx2Vn6Bw9Rc4Ht8E'
ASKED = 'vt-fixture-asked-Pw4Rz8Qe1Ty6Ko3M'
NEW = {'saved': SAVED, 'picked': PICKED, 'minted': MINTED, 'minted-once': MINTED_TWICE, 'asked': ASKED,
       'kept': KEPT, 'restarted': RESTARTED, 'held': HELD, 'piped': PIPED}
PENDING_EXIT = 75
LONG = 'я' * 144
APP = 'test://Agents/GitHub App'
APP_TOKEN = 'vt-fixture-app-token-Rk4Wn8Pz1Hc6'

# Prints each value in the ways a command leaks one, then what it can see.
SHOW_ENV = r'''
import base64, hashlib, os, sys, time
value, slash = os.environ["T"].encode(), os.environ["S"].encode()
out = sys.stdout.buffer
out.write(b"raw:" + value + b"\n"); out.flush()
half = len(value) // 2
out.write(b"split:" + value[:half]); out.flush(); time.sleep(.3); out.write(value[half:] + b"\n"); out.flush()
out.write(b"b64:" + base64.b64encode(value) + b"\n")
out.write(b"slash-std:" + base64.b64encode(slash) + b"\n")
out.write(b"slash-url:" + base64.urlsafe_b64encode(slash) + b"\n"); out.flush()
sys.stderr.buffer.write(b"err:" + value + b"\n"); sys.stderr.flush()
hits = 0
for pid in filter(str.isdigit, os.listdir("/proc")):
    try:
        hits += value in open(f"/proc/{pid}/cmdline", "rb").read()
    except OSError:
        pass
try:
    parent = value in open(f"/proc/{os.getppid()}/environ", "rb").read()
except OSError:
    parent = False
print("sha", hashlib.sha256(value).hexdigest(), hashlib.sha256(slash).hexdigest(), flush=True)
print("argv-hits", hits, "parent-env", int(parent), flush=True)
sys.exit(7)
'''

SHOW_TWO = r'''
import hashlib, os
print("sha", hashlib.sha256(os.environ["A"].encode()).hexdigest(), hashlib.sha256(os.environ["B"].encode()).hexdigest())
'''

SHOW_STDIN = r'''
import hashlib, sys
print("sha", hashlib.sha256(sys.stdin.buffer.read()).hexdigest())
'''

SHOW_FILE = r'''
import hashlib, json, os, sys, time
path = os.environ["KUBECONFIG"]
print(json.dumps({"path": path, "dir": oct(os.stat(os.path.dirname(path)).st_mode & 0o777),
                  "file": oct(os.stat(path).st_mode & 0o777),
                  "sha": hashlib.sha256(open(path, "rb").read()).hexdigest()}), flush=True)
time.sleep(float(sys.argv[1]) if len(sys.argv) > 1 else 0)
'''

# Mints a token as a real command would: from somewhere of its own (a file
# here), never its arguments; counts its runs.
# Prints its source's text and logs that it ran; with a third path, once that exists.
MINT = r'''
import pathlib, sys, time
source, runs, *until = map(pathlib.Path, sys.argv[1:])
with open(runs, "a") as log:
    log.write("ran\n")
while until and not until[0].exists():
    time.sleep(.05)
sys.stdout.write(source.read_text())
'''

MARK = r'''
import pathlib, sys
pathlib.Path(sys.argv[1]).write_text("ran")
'''


def app_key(folder):
    """A throwaway RSA key in GitHub's PKCS#1 form, and its public half."""
    key, public = folder / 'app.pem', folder / 'app.pub'
    made = subprocess.run(['openssl', 'genrsa', '-traditional', '-out', key, '2048'], capture_output=True)
    if made.returncode != 0:
        subprocess.run(['openssl', 'genrsa', '-out', key, '2048'], check=True, capture_output=True)
    subprocess.run(['openssl', 'rsa', '-in', key, '-pubout', '-out', public], check=True, capture_output=True)
    return key.read_text(), public


class GitHub:
    """GitHub's two App calls, on loopback: the installation of `vendetta-corp/app-test`
    and a token for it, each only for a JWT the App's key signed."""

    def __init__(self, public):
        self.public, self.seen = public, []
        github = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def reply(self, status, body):
                data = json.dumps(body).encode()
                self.send_response(status)
                self.send_header('Content-Type', 'application/json')
                self.send_header('Content-Length', str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def answer(self):
                length = int(self.headers.get('Content-Length') or 0)
                body = self.rfile.read(length) if length else b''
                claims = github.verified(self.headers.get('Authorization', ''))
                github.seen.append((self.command, self.path, claims, body.decode()))
                if claims is None:
                    return self.reply(401, {'message': 'A JSON web token could not be decoded'})
                if self.command == 'GET' and self.path == '/repos/vendetta-corp/app-test/installation':
                    return self.reply(200, {'id': 4242})
                if self.command == 'GET' and self.path.startswith('/repos/'):
                    return self.reply(404, {'message': 'Not Found'})
                if self.command == 'POST' and self.path == '/app/installations/4242/access_tokens':
                    return self.reply(201, {'token': APP_TOKEN, 'expires_at': '2099-01-01T00:00:00Z'})
                return self.reply(404, {'message': 'Not Found'})

            do_GET = do_POST = answer

        self.server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.url = f'http://127.0.0.1:{self.server.server_address[1]}'

    def verified(self, header):
        """The JWT's claims when its RS256 signature is the key's, else None."""
        if not header.startswith('Bearer '):
            return None
        parts = header[len('Bearer '):].split('.')
        if len(parts) != 3:
            return None
        decode = lambda part: base64.urlsafe_b64decode(part + '=' * (-len(part) % 4))
        with tempfile.TemporaryDirectory() as folder:
            signature, signed = Path(folder) / 'sig', Path(folder) / 'data'
            signature.write_bytes(decode(parts[2]))
            signed.write_text(f'{parts[0]}.{parts[1]}')
            checked = subprocess.run(['openssl', 'dgst', '-sha256', '-verify', self.public, '-signature',
                                      signature, signed], capture_output=True)
        if checked.returncode != 0:
            return None
        return json.loads(decode(parts[1]))

    def close(self):
        self.server.shutdown()


def main():
    world = secrets_world.World('secrets-exec')
    # The worker's once-a-minute sweep of folders a killed CLI left, every second here.
    world.env['VENDETTA_TEST_SECRETS_SWEEP_MS'] = '1000'
    code = 1
    try:
        key, public = app_key(world.root)
        (world.vault / 'items.json').write_text(json.dumps({'vaults': fake.VAULTS, 'items': fake.ITEMS + [
            {'id': 'i-app', 'vault': 'v-agents', 'title': 'GitHub App', 'kind': 'note',
             'fields': {'password': key}}]}))
        # A second password manager, with an Agents of its own.
        other = world.root / 'other'
        other.mkdir()
        (other / 'items.json').write_text(json.dumps({'items': [], 'vaults': [
            {'id': 'o-agents', 'name': 'Agents', 'writable': True},
            {'id': 'o-spare', 'name': 'Spare', 'writable': True},
            # Names no reference can hold: too long, and with a control character.
            {'id': 'o-long', 'name': LONG, 'writable': True},
            {'id': 'o-tab', 'name': 'two\tparts', 'writable': True},
            {'id': 'o\tid', 'name': 'three\tparts', 'writable': True}]}))
        world.write_config(fake.table(other, 'other-secrets', 'other'))
        github = GitHub(public)
        world.stack.callback(github.close)
        world.start()
        world.trust('other')
        a1 = world.agent('a1', 'alpha')
        scripts = world.root / 'bin'
        scripts.mkdir()
        for name, text in (('show_env.py', SHOW_ENV), ('show_two.py', SHOW_TWO), ('show_stdin.py', SHOW_STDIN),
                           ('show_file.py', SHOW_FILE),
                           ('mark.py', MARK), ('mint.py', MINT)):
            (scripts / name).write_text(text)
        python = sys.executable
        secrets_dir = world.root / 'run' / 'vendetta' / 'secrets'
        visible = {'agent_vaults': ['test://Agents']}
        allowed = {**visible, 'allow': [{'item': GITHUB, 'projects': ['alpha']}, {'item': SLASH},
                                        {'item': NPM}, {'item': KUBE}, {'item': APP}]}

        def clean(result, *labels):
            """No fixture or new value, or its base64, in a command's output."""
            text = (result['stdout'] + result['stderr']).encode()
            found = [label for label, secret in {**fake.values(), **NEW, 'marker': fake.MARKER}.items()
                     if any(form in text for form in fake.forms(secret))]
            assert not found, f'{found} reached the agent'

        def env_and_redaction():
            world.reset()
            world.policy(**allowed)
            result = a1.cli('exec', '--env', f'T={GITHUB}', '--env', f'S={SLASH}', '--', python,
                            scripts / 'show_env.py')
            clean(result)
            assert result['code'] == 7, world.redact(result)
            out = result['stdout']
            for line in ('raw:[secret]', 'split:[secret]', 'b64:[secret]', 'slash-std:[secret]',
                         'slash-url:[secret]'):
                assert line in out.splitlines(), (line, out)
            assert 'err:[secret]' in result['stderr'].splitlines(), result['stderr']
            assert f'sha {sha(fake.value(GITHUB))} {sha(fake.value(SLASH))}' in out, 'the command got another value'
            assert 'argv-hits 0 parent-env 0' in out, out
            entry = next(entry for entry in world.audit() if entry['action'] == 'reveal' and entry['outcome'] == 'ok')
            assert entry['program'] == Path(python).name and entry['granted'] == {'by': 'allow'}, entry
            assert 'show_env' not in json.dumps(entry), 'the audit holds a command argument'
        world.check('exec --env hands the command its values, never in argv, and redacts them, '
                    'split or in base64; its exit status comes back', env_and_redaction)

        def stdin():
            world.reset()
            world.policy(**allowed)
            result = a1.cli('exec', '--stdin', NPM, '--', python, scripts / 'show_stdin.py')
            clean(result)
            assert result['code'] == 0 and f'sha {sha(fake.value(NPM))}' in result['stdout'], world.redact(result)
        world.check('exec --stdin pipes the value into the command', stdin)

        def file():
            world.reset()
            world.policy(**allowed)
            result = a1.cli('exec', '--file', f'KUBECONFIG={KUBE}', '--', python, scripts / 'show_file.py')
            clean(result)
            assert result['code'] == 0, world.redact(result)
            shown = json.loads(result['stdout'].splitlines()[0])
            assert shown['sha'] == sha(fake.value(KUBE)), 'the file holds another value'
            assert shown['dir'] == '0o700' and shown['file'] == '0o600', shown
            path = Path(shown['path'])
            assert path.parent.parent == secrets_dir and path.parent.name.startswith('exec-'), shown
            assert not path.exists() and not path.parent.exists(), 'the file outlived its command'
        world.check("exec --file writes a private file in a private folder, gone when the command ends", file)

        def sweep():
            world.require('exec')
            world.reset()
            world.policy(**allowed)
            running = a1.start([BINARY, 'secret', 'exec', '--file', f'KUBECONFIG={KUBE}', '--', python,
                                scripts / 'show_file.py', '300'], timeout=400)
            folder = wait(lambda: next(iter(secrets_dir.glob('exec-*')), None), 'exec made no folder', timeout=30)
            [cli] = a1.processes(f'KUBECONFIG={KUBE}')
            alive = secrets_dir / f'exec-{os.getpid()}-{start_time(os.getpid())}'
            stale = [secrets_dir / 'exec-4194300-1', secrets_dir / f'exec-{os.getpid()}-1']
            for path in (alive, *stale):
                path.mkdir(mode=0o700)
            # A link in the folder's place: the sweep may remove the link, never what it points at.
            canary = world.root / 'canary'
            canary.mkdir()
            (canary / 'kept').write_text('canary')
            (secrets_dir / 'exec-1-1').symlink_to(canary, target_is_directory=True)
            os.kill(cli, signal.SIGKILL)
            # Checked at once: the sweep can take it only once the killed CLI is reaped.
            assert folder.exists(), 'nothing was left to sweep'
            for pid in a1.processes(str(scripts / 'show_file.py')):
                os.kill(pid, signal.SIGKILL)
            a1.finish(running, timeout=60)
            wait(lambda: not folder.exists() and not any(path.exists() for path in stale),
                 'the worker did not sweep a folder whose CLI is gone', timeout=30, every=.1)
            assert alive.exists(), 'the sweep removed a running CLI\'s folder'
            assert (canary / 'kept').read_text() == 'canary', 'the sweep followed a link'
            alive.rmdir()
            (secrets_dir / 'exec-1-1').unlink(missing_ok=True)
        world.check("the worker sweeps the folder a killed CLI left, no running one's, and never "
                    'follows a link', sweep)

        def pending_then_request():
            world.reset()
            world.policy(**visible)
            marker = world.root / 'marker-pending'
            result = a1.cli('exec', '--wait', '0', '--reason', 'deploy', '--env', f'T={CLOUDFLARE}', '--',
                            python, scripts / 'mark.py', marker)
            assert result['code'] == PENDING_EXIT, world.redact(result)
            [request] = world.requests()
            assert request['id'] in result['stdout'] + result['stderr'], result
            assert request['reason'] == 'deploy' and 'mark.py' in request['command'], request
            assert not marker.exists(), 'the command ran undecided'
            world.owner('secret_decide', {'request': request['id'], 'allow': True})
            result = a1.cli('exec', '--request', request['id'], '--env', f'T={CLOUDFLARE}', '--', python,
                            scripts / 'mark.py', marker)
            clean(result)
            assert result['code'] == 0 and marker.exists(), world.redact(result)
        world.check('an undecided exec exits 75 with the request id; --request picks the decision up',
                    pending_then_request)

        def request():
            world.reset()
            world.policy(**allowed)
            result = a1.cli('request', GITHUB)
            clean(result)
            assert result['code'] == 0 and 'allow' in result['stdout'], world.redact(result)
            world.policy(**visible)
            result = a1.cli('request', CLOUDFLARE, '--wait', '0', '--reason', 'deploy soon')
            clean(result)
            assert result['code'] == PENDING_EXIT, world.redact(result)
            [asked] = world.requests()
            assert asked['id'] in result['stdout'] + result['stderr'], result
            assert asked['reason'] == 'deploy soon' and not asked.get('command'), asked
            world.owner('secret_decide', {'request': asked['id'], 'allow': True})
            result = a1.cli('request', CLOUDFLARE, '--request', asked['id'], '--json')
            clean(result)
            assert result['code'] == 0, world.redact(result)
            answer = json.loads(result['stdout'])
            assert answer['state'] == 'granted' and answer['granted']['by'] == 'grant', answer
            # The session grant covers exec without asking again.
            marker = world.root / 'marker-requested'
            result = a1.cli('exec', '--wait', '1', '--env', f'T={CLOUDFLARE}', '--', python, scripts / 'mark.py',
                            marker)
            clean(result)
            assert result['code'] == 0 and marker.exists() and world.requests() == [], world.redact(result)
        world.check('request asks for a grant ahead, prints its state and request, never a value; '
                    'exec then needs no card', request)

        def request_reads_only_while_its_grant_stands():
            world.reset()
            world.policy(**visible)
            marker = world.root / 'marker-once'
            run = ['exec', '--env', f'T={CLOUDFLARE}', '--', python, scripts / 'mark.py', marker]
            result = a1.cli(run[0], '--wait', '0', *run[1:])
            assert result['code'] == PENDING_EXIT, world.redact(result)
            [once] = world.requests()
            world.owner('secret_decide', {'request': once['id'], 'allow': True, 'scope': 'once'})
            result = a1.cli(run[0], '--request', once['id'], *run[1:])
            clean(result)
            assert result['code'] == 0 and marker.exists(), world.redact(result)
            marker.unlink()
            for again in ([run[0], '--request', once['id'], *run[1:]], ['request', CLOUDFLARE, '--request', once['id']]):
                result = a1.cli(*again)
                clean(result)
                assert result['code'] not in (0, PENDING_EXIT) and not marker.exists(), world.redact(result)
                assert 'expired' in (result['stdout'] + result['stderr']).lower(), result
            # Without --request it asks anew.
            result = a1.cli(run[0], '--wait', '0', *run[1:])
            assert result['code'] == PENDING_EXIT and not marker.exists(), world.redact(result)
            [session] = world.requests()
            world.owner('secret_decide', {'request': session['id'], 'allow': True})
            [grant] = [grant for grant in world.owner('secret_grants')['grants'] if grant['request'] == session['id']]
            world.owner('secret_revoke', {'grant': grant['id']})
            result = a1.cli(run[0], '--request', session['id'], *run[1:])
            assert result['code'] not in (0, PENDING_EXIT) and not marker.exists(), world.redact(result)
        world.check('a request id reads only while its grant stands: a once grant used, or a revoked one, '
                    'runs nothing through --request', request_reads_only_while_its_grant_stands)

        def request_keeps_its_references():
            world.reset()
            world.policy(**visible)
            result = a1.cli('exec', '--wait', '0', '--env', f'A={CLOUDFLARE}', '--env', f'B={NPM}', '--', python,
                            scripts / 'show_two.py')
            assert result['code'] == PENDING_EXIT, world.redact(result)
            [asked] = world.requests()
            world.owner('secret_decide', {'request': asked['id'], 'allow': True})
            # Another reference in one's place: refused, nothing runs.
            result = a1.cli('exec', '--request', asked['id'], '--env', f'A={GITHUB}', '--env', f'B={NPM}', '--',
                            python, scripts / 'show_two.py')
            clean(result)
            assert result['code'] not in (0, PENDING_EXIT) and 'sha' not in result['stdout'], world.redact(result)
            # The same ones in the other order: each variable gets its own value.
            result = a1.cli('exec', '--request', asked['id'], '--env', f'B={NPM}', '--env', f'A={CLOUDFLARE}', '--',
                            python, scripts / 'show_two.py')
            clean(result)
            assert result['code'] == 0, world.redact(result)
            assert f'sha {sha(fake.value(CLOUDFLARE))} {sha(fake.value(NPM))}' in result['stdout'], \
                'a value went to another reference\'s variable'
        world.check('--request reads only the references it was for, each into its own variable, in any order',
                    request_keeps_its_references)

        def denied():
            world.reset()
            world.policy(**visible)
            marker = world.root / 'marker-denied'
            result = a1.cli('exec', '--wait', '0', '--env', f'T={CLOUDFLARE}', '--', python, scripts / 'mark.py',
                            marker)
            assert result['code'] == PENDING_EXIT, world.redact(result)
            [request] = world.requests()
            world.owner('secret_decide', {'request': request['id'], 'allow': False})
            result = a1.cli('exec', '--request', request['id'], '--env', f'T={CLOUDFLARE}', '--', python,
                            scripts / 'mark.py', marker)
            assert result['code'] not in (0, PENDING_EXIT) and not marker.exists(), result
            assert 'denied' in (result['stdout'] + result['stderr']).lower(), result
        world.check('a denied exec runs nothing', denied)

        def save_into_save_vault():
            world.reset()
            world.policy(agent_vaults=['test://Agents'], save_vaults=['test://Agents'])
            result = a1.cli('save', '--vault', 'Agents', '--title', 'Deploy token', '--note', 'zone:read',
                            stdin=SAVED)
            clean(result)
            assert result['code'] == 0 and 'test://Agents/Deploy token' in result['stdout'], result
            assert world.requests() == []
            [saved] = fake.calls(world.vault, 'save')
            assert saved['args']['vault'] == 'v-agents' and saved['args']['title'] == 'Deploy token', saved
            assert saved['args']['fields']['password']['sha256'] == sha(SAVED), 'the provider got another value'
            assert saved['args'].get('note') == 'zone:read', saved
            answer = world.owner('secret_reveal', {'references': ['test://Agents/Deploy token']})
            assert sha(answer['values'][0]['value']) == sha(SAVED)
        world.check('save puts stdin into a save vault without asking', save_into_save_vault)

        def save_with_approval():
            world.require('save', 'secret_save')
            world.reset()
            world.policy(agent_vaults=['test://Agents', 'test://Personal', 'test://Shared'])
            waiting = a1.start([BINARY, 'secret', 'save', '--vault', 'Agents', '--title', 'Picked token',
                                '--reason', 'new deploy key'], stdin=PICKED)
            request = world.request_of(a1)
            assert request['access'] == 'save' and not request.get('items'), request
            target = request['save']
            assert target['vault']['name'] == 'Agents' and target['title'] == 'Picked token', target
            assert target['fields'] == ['password'], target
            assert [vault['name'] for vault in target['vaults']][0] == 'Agents', target
            assert {vault['name'] for vault in target['vaults']} == {'Agents', 'Personal'}, \
                'the vaults offered are not those agents see and the provider writes'
            assert 'always' not in request['scopes'], request
            world.owner('secret_decide', {'request': request['id'], 'allow': True, 'vault': 'v-personal'})
            result = a1.finish(waiting)
            clean(result)
            assert result['code'] == 0 and 'test://Personal/Picked token' in result['stdout'], result
            [saved] = [call for call in fake.calls(world.vault, 'save') if call['args']['title'] == 'Picked token']
            assert saved['args']['vault'] == 'v-personal', saved
            entry = next(entry for entry in world.audit() if entry['action'] == 'save')
            assert entry['outcome'] == 'ok' and entry['items'][0]['vault'] == 'Personal', entry
        world.check("a save outside save_vaults asks the owner, who may pick another vault", save_with_approval)

        def save_read_only():
            world.reset()
            world.policy(yolo=True, agent_vaults=['test://Agents', 'test://Shared'])
            result = a1.cli('save', '--vault', 'Shared', '--title', 'Nope', stdin='vt-fixture-unsaved-x1')
            assert result['code'] != 0 and 'read' in (result['stdout'] + result['stderr']).lower(), result
            assert not [call for call in fake.calls(world.vault, 'save') if call['args']['title'] == 'Nope']
            result = a1.cli('save', '--vault', 'Personal', '--title', 'Hidden', stdin='vt-fixture-unsaved-x2')
            assert result['code'] != 0, 'YOLO saved into a vault agents do not see'
        world.check('a save into a read-only or unseen vault is refused, YOLO or not', save_read_only)

        def save_from():
            world.reset()
            world.policy(agent_vaults=['test://Agents', 'test://Personal'], save_vaults=['test://Agents'])
            source, runs = world.root / 'mint-source', world.root / 'mint-runs'
            source.write_text(MINTED + '\n')
            result = a1.cli('save', '--vault', 'Agents', '--title', 'Minted', '--from', '--', python,
                            scripts / 'mint.py', source, runs)
            clean(result)
            assert result['code'] == 0 and 'test://Agents/Minted' in result['stdout'], result
            [saved] = [call for call in fake.calls(world.vault, 'save') if call['args']['title'] == 'Minted']
            assert saved['args']['fields']['password']['sha256'] in (sha(MINTED), sha(MINTED + '\n')), \
                'the provider got another value'
            # Asked for, then picked up with --request: the command mints once.
            source.write_text(MINTED_TWICE + '\n')
            runs.unlink()
            mint = ['save', '--vault', 'Personal', '--title', 'Minted once', '--from', '--', python,
                    scripts / 'mint.py', source, runs]
            result = a1.cli(mint[0], '--wait', '0', *mint[1:])
            clean(result)
            assert result['code'] == PENDING_EXIT, result
            assert not runs.exists(), 'the minting command ran before the owner decided'
            [request] = world.requests()
            assert request['save']['title'] == 'Minted once', request
            world.owner('secret_decide', {'request': request['id'], 'allow': True})
            result = a1.cli(mint[0], '--request', request['id'], *mint[1:])
            clean(result)
            assert result['code'] == 0 and 'test://Personal/Minted once' in result['stdout'], result
            assert runs.read_text().count('ran') == 1, 'the minting command ran again for --request'
            # The request is spent: no second item from it.
            result = a1.cli(mint[0], '--request', request['id'], *mint[1:])
            clean(result)
            assert result['code'] not in (0, PENDING_EXIT), result
            assert runs.read_text().count('ran') == 1, 'the minting command ran for a spent request'
            [saved] = [call for call in fake.calls(world.vault, 'save') if call['args']['title'] == 'Minted once']
            assert saved['args']['fields']['password']['sha256'] in (sha(MINTED_TWICE), sha(MINTED_TWICE + '\n'))
            # Denied: nothing is minted at all.
            runs.unlink()
            result = a1.cli(mint[0], '--wait', '0', *mint[1:])
            assert result['code'] == PENDING_EXIT, result
            [request] = world.requests()
            world.owner('secret_decide', {'request': request['id'], 'allow': False})
            result = a1.cli(mint[0], '--request', request['id'], *mint[1:])
            assert result['code'] not in (0, PENDING_EXIT) and 'the owner said no' in result['stderr'], result
            assert not runs.exists(), 'the minting command ran for a denied save'
        world.check('save --from keeps a minted value from the agent, and mints once the owner allows it',
                    save_from)

        source, runs = world.root / 'mint-source', world.root / 'mint-runs'

        def mint(title, *arguments, until=None):
            """A `save --from` whose command logs that it ran."""
            return ['save', '--title', title, *arguments, '--from', '--', python, scripts / 'mint.py',
                    source, runs, *([until] if until else [])]

        def kept_request(result):
            """The request a failed save's value waits under."""
            clean(result)
            assert result['code'] not in (0, PENDING_EXIT), result
            _, found = result['stderr'].split('`--request ', 1)
            return found.split('`', 1)[0]

        def save_checked_first():
            world.reset()
            world.policy(agent_vaults=['test://Agents', 'test://Shared', 'other://Agents', 'other://Spare'],
                         save_vaults=['test://Agents', 'test://Shared', 'other://Agents', 'other://Spare'])
            source.write_text(MINTED)
            runs.unlink(missing_ok=True)
            before = len(fake.calls(world.vault, 'save')) + len(fake.calls(other, 'save'))

            def refused(words, *arguments, title='Never'):
                result = a1.cli(*mint(title, *arguments))
                clean(result)
                assert result['code'] not in (0, PENDING_EXIT), result
                assert all(word in result['stderr'] for word in words), (words, result)
                assert not runs.exists(), f'the command ran before {words} was refused'
                return result['stderr']
            refused(['secrets_ambiguous', 'other://Agents, test://Agents'], '--vault', 'Agents')
            # Personal is there and not this agent's: it reads as any name nothing has.
            unseen = refused(['secrets_not_found', 'no vault named'], '--vault', 'Personal')
            assert unseen.replace('Personal', 'Nowhere') == refused(['secrets_not_found'], '--vault', 'Nowhere')
            assert 'test' not in unseen and 'other' not in unseen, unseen
            refused(['secrets_read_only', 'takes no new items'], '--vault', 'Shared')
            refused(['title is 1 to 256 bytes'], '--vault', 'Spare', title='two\nlines')
            fake.set_state(other, 'locked')
            refused(['secrets_locked', 'other://', 'is locked'], '--vault', 'Spare')
            refused(['secrets_locked', 'is locked'], '--vault', 'other://Spare')
            fake.set_state(other, 'ready')
            assert len(fake.calls(world.vault, 'save')) + len(fake.calls(other, 'save')) == before
            result = a1.cli(*mint('Spare · 2026', '--vault', 'Spare', '--note', 'Pages: write · CI'))
            clean(result)
            assert result['code'] == 0 and 'other://Spare/Spare · 2026' in result['stdout'], result
            assert runs.read_text().count('ran') == 1
            # A value on stdin is made already: refused or not, it waits for a vault that takes it.
            for vault, words, state in (('Nowhere', 'secrets_not_found', 'ready'), ('Spare', 'secrets_locked', 'locked'),
                                        ('other://Spare', 'secrets_locked', 'locked')):
                fake.set_state(other, state)
                result = a1.cli('save', '--vault', vault, '--title', 'Piped', '--field', 'a.b', stdin=PIPED)
                request = kept_request(result)
                assert words in result['stderr'], (words, result)
            fake.set_state(other, 'ready')
            # The retry gives its one field another name.
            result = a1.cli('save', '--vault', 'Spare', '--title', 'Piped', '--field', 'token', '--request', request)
            clean(result)
            assert result['code'] == 0 and 'other://Spare/Piped' in result['stdout'], result
            fields = fake.calls(other, 'save')[-1]['args']['fields']
            assert list(fields) == ['token'] and fields['token']['sha256'] == sha(PIPED), fields
            # The owner has every vault, so two by one name are both named.
            done = world.cli('save', '--vault', 'Agents', '--title', 'Never', stdin=MINTED)
            assert done.returncode != 0 and 'other://Agents, test://Agents' in done.stderr, world.redact(done.stderr)
        world.check('save --from runs its command only once the vault, by its plain name, takes the save',
                    save_checked_first)

        def save_into_an_odd_name():
            world.reset()
            world.policy(agent_vaults=['other://*'], save_vaults=['other://*'])
            source.write_text(MINTED)
            # The worker's memory holds this one throughout: it is the same worker to the end.
            request = kept_request(a1.cli('save', '--vault', 'Nowhere', '--title', 'Waits', stdin=PIPED))
            for vault, named in (('o-long', 'o-long'), (LONG, 'o-long'), ('o-tab', 'o-tab'), ('two\tparts', 'o-tab'),
                                 ('other://o-tab', 'o-tab')):
                runs.unlink(missing_ok=True)
                title = f'Odd {len(fake.calls(other, "save"))}'
                result = a1.cli(*mint(title, '--vault', vault))
                clean(result)
                assert result['code'] == 0 and f'Saved other://{named}/{title}' in result['stdout'], result
                saved = fake.calls(other, 'save')[-1]['args']
                assert (saved['vault'], saved['title']) == (named, title), saved
            done = world.cli('save', '--vault', 'o-long', '--title', 'By the owner', stdin=MINTED)
            assert done.returncode == 0 and 'Saved other://o-long/By the owner' in done.stdout, world.redact(done.stderr)
            # One that neither its name nor its id can name takes no save, and runs no command.
            runs.unlink(missing_ok=True)
            before = len(fake.calls(other, 'save'))
            for vault in ('three\tparts', 'o\tid'):
                result = a1.cli(*mint('Never', '--vault', vault))
                clean(result)
                assert result['code'] not in (0, PENDING_EXIT), result
                assert "neither the vault's name nor its id" in result['stderr'], result
            assert not runs.exists() and len(fake.calls(other, 'save')) == before
            result = a1.cli('save', '--vault', 'Spare', '--title', 'Waited', '--request', request)
            clean(result)
            assert result['code'] == 0, result
        world.check('a vault whose name no reference can hold is saved into by its id, or refused before the '
                    'command, and the worker lives', save_into_an_odd_name)

        def save_fails_after():
            world.reset()
            world.policy(agent_vaults=['test://Agents', 'other://Spare'],
                         save_vaults=['test://Agents', 'other://Spare'])
            source.write_text(KEPT)
            runs.unlink(missing_ok=True)
            # A provider's own words could hold what it was given: only the code shows.
            (other / 'fail_save').write_text(f'secrets_failed: could not store {KEPT}')
            result = a1.cli(*mint('Kept', '--vault', 'Spare'))
            request = kept_request(result)
            assert 'secrets_failed: the password manager failed' in result['stderr'], result
            assert 'could not store' not in result['stderr'], result
            assert not [item for item in fake.calls(other, 'reveal')]
            # The same command goes on with it, elsewhere too, and mints nothing.
            result = a1.cli(*mint('Kept', '--vault', 'Agents', '--request', request))
            clean(result)
            assert result['code'] == 0 and 'test://Agents/Kept' in result['stdout'], result
            saved = fake.calls(world.vault, 'save')[-1]
            assert saved['args']['fields']['password']['sha256'] == sha(KEPT), 'another value was saved'
            result = a1.cli(*mint('Kept', '--vault', 'Agents', '--request', request))
            assert result['code'] not in (0, PENDING_EXIT) and 'secrets_expired' in result['stderr'], result
            assert runs.read_text().count('ran') == 1, 'the minting command ran again'
            # A note that does not fit is named and left out; what fits waits with the value.
            result = a1.cli('save', '--vault', 'Spare', '--title', 'Noted', '--username', 'bot', '--note', 'n' * 1025,
                            stdin=PIPED)
            request = kept_request(result)
            assert 'does not fit: the note;' in result['stderr'], result
            result = a1.cli('save', '--vault', 'Spare', '--title', 'Noted', '--note', 'short', '--request', request)
            clean(result)
            assert result['code'] == 0, result
            saved = fake.calls(other, 'save')[-1]['args']
            assert (saved['username'], saved['note']) == ('bot', 'short'), saved
            # Its refusal is not the owner's: the value waits.
            (other / 'fail_save').write_text('secrets_denied: this account may not write')
            result = a1.cli(*mint('Refused', '--vault', 'Spare'))
            kept_request(result)
            assert 'secrets_denied: the password manager refused it' in result['stderr'], result
            assert 'the owner' not in result['stderr'], result
            # More than any vault takes is lost, and said to be.
            source.write_text(KEPT * 1000)
            result = a1.cli(*mint('Long', '--vault', 'Spare'))
            clean(result)
            assert 'the value is lost' in result['stderr'] and '--request' not in result['stderr'], result
        world.check('a save that fails after its command keeps the value for --request', save_fails_after)

        def owner_gate():
            world.reset()
            world.policy(**visible)
            done = world.cli('exec', '--env', f'T={GITHUB}', '--env', f'S={SLASH}', '--', python,
                             str(scripts / 'show_env.py'))
            assert done.returncode == 7 and f'sha {sha(fake.value(GITHUB))}' in done.stdout, world.redact(
                done.stdout + done.stderr)
            assert world.requests() == []
            entry = next(entry for entry in world.audit() if entry['action'] == 'reveal' and entry['outcome'] == 'ok')
            assert entry['actor'] == {'kind': 'owner'}, entry
            marker = world.root / 'marker-script'
            script = subprocess.run([str(BINARY), 'secret', 'exec', '--env', f'T={GITHUB}', '--', python,
                                     str(scripts / 'mark.py'), str(marker)], env=world.env, capture_output=True,
                                    text=True, timeout=60, stdin=subprocess.DEVNULL, start_new_session=True)
            if any(text in script.stderr for text in secrets_world.MISSING_CLI):
                raise secrets_world.Pending('vendetta secret exec')
            assert script.returncode != 0 and not marker.exists(), 'a script with no terminal read a value'
            # Its save is refused at once, and so is that of an agent the worker never lists, as it has
            # no terminal: the worker answered, so nothing waits.
            for caller in ([], [python, '-c', UNLISTED]):
                began = time.monotonic()
                script = subprocess.run([*caller, str(BINARY), 'secret', 'save', '--vault', 'Agents', '--title', 'Script'],
                                        env=world.env, capture_output=True, text=True, timeout=60, input=PIPED,
                                        start_new_session=True)
                took = time.monotonic() - began
                assert script.returncode not in (0, PENDING_EXIT), script.returncode
                assert 'The worker did not keep the value' in script.stderr \
                    and 'owner_only: secret_save is for' in script.stderr, world.redact(script.stderr)
                assert 'does not answer' not in script.stderr and '--request' not in script.stderr, \
                    world.redact(script.stderr)
                assert took < 8, f'refused after {took:.1f} s'
                assert PIPED not in script.stdout + script.stderr, 'the refusal shows the value'
        world.check("the owner's own exec needs no card; a script's is refused, and its save at once", owner_gate)

        def ask():
            world.require('ask', 'secret_ask')
            world.reset()
            world.policy(**visible)
            run = ['--env', 'T', '--env', 'S', '--', python, scripts / 'show_env.py']
            result = a1.cli('ask', '--label', 'GitHub 2FA code', '--reason', 'sign in', '--wait', '0', *run)
            assert result['code'] == PENDING_EXIT, world.redact(result)
            [asked] = world.requests()
            assert asked['id'] in result['stdout'] + result['stderr'], result
            assert asked['access'] == 'ask' and asked['ask']['label'] == 'GitHub 2FA code', asked
            assert asked['reason'] == 'sign in' and 'show_env.py' in asked['command'], asked
            # Allowing an ask needs the value; Deny or a value for another card is refused.
            world.owner('secret_decide', {'request': asked['id'], 'allow': True}, error=True)
            world.owner('secret_decide', {'request': asked['id'], 'allow': True, 'value': ASKED})
            assert all(ASKED not in json.dumps(request) for request in world.requests()), 'a request shows the value'
            result = a1.cli('ask', '--label', 'GitHub 2FA code', '--request', asked['id'], *run)
            clean(result)
            assert result['code'] == 7, world.redact(result)
            assert 'raw:[secret]' in result['stdout'].splitlines(), result['stdout']
            assert f'sha {sha(ASKED)} {sha(ASKED)}' in result['stdout'], 'the command got another value'
            assert 'argv-hits 0 parent-env 0' in result['stdout'], result['stdout']
            # Given once: the same request again gets nothing.
            result = a1.cli('ask', '--label', 'GitHub 2FA code', '--request', asked['id'], *run)
            clean(result)
            assert result['code'] not in (0, 7, PENDING_EXIT) and 'sha' not in result['stdout'], world.redact(result)
            entry = next(entry for entry in world.audit() if entry['action'] == 'reveal' and entry.get('access') == 'ask')
            assert entry['label'] == 'GitHub 2FA code' and entry['program'] == Path(python).name, entry
            # A denied ask runs nothing.
            marker = world.root / 'marker-asked'
            result = a1.cli('ask', '--label', 'PIN', '--wait', '0', '--stdin', '--', python, scripts / 'mark.py', marker)
            assert result['code'] == PENDING_EXIT, world.redact(result)
            [denied] = world.requests()
            world.owner('secret_decide', {'request': denied['id'], 'allow': False})
            result = a1.cli('ask', '--label', 'PIN', '--request', denied['id'], '--stdin', '--', python,
                            scripts / 'mark.py', marker)
            assert result['code'] not in (0, PENDING_EXIT) and not marker.exists(), world.redact(result)
            # Nothing waits for confirmation: an agent's confirm asks nothing.
            result = a1.cli('confirm')
            assert result['code'] == 0 and 'Nothing waits' in result['stdout'], world.redact(result)
            assert world.requests() == [], world.requests()
        world.check("ask hands a value the owner typed on the agent's card to one command, once, redacted; "
                    'a denied one runs nothing; confirm with nothing pending asks nothing', ask)

        def github_app():
            world.reset()
            world.policy(**allowed)
            github.seen.clear()
            result = a1.cli('exec', '--github-app', f'A={APP}', '--app-id', '777', '--repo',
                            'vendetta-corp/app-test', '--github-api', github.url, '--env', f'B={NPM}', '--',
                            python, scripts / 'show_two.py')
            clean(result)
            body = ''.join(line for line in key.splitlines() if not line.startswith('-----'))
            assert body[40:80] not in result['stdout'] + result['stderr'], 'the App key reached the agent'
            assert result['code'] == 0, world.redact(result)
            assert f'sha {sha(APP_TOKEN)} {sha(fake.value(NPM))}' in result['stdout'], result['stdout']
            calls = [(method, path) for method, path, _, _ in github.seen]
            assert calls == [('GET', '/repos/vendetta-corp/app-test/installation'),
                             ('POST', '/app/installations/4242/access_tokens')], github.seen
            claims = github.seen[0][2]
            assert claims['iss'] == '777' and claims['exp'] - claims['iat'] == 600, claims
            assert json.loads(github.seen[1][3]) == {'repositories': ['app-test']}, github.seen[1]
            shown = a1.cli('exec', '--github-app', f'T={APP}', '--app-id', '777', '--repo', 'vendetta-corp/app-test',
                           '--github-api', github.url, '--', 'sh', '-c', 'echo "raw:$T"')
            assert 'raw:[secret]' in shown['stdout'].splitlines(), world.redact(shown)
            missing = a1.cli('exec', '--github-app', f'T={APP}', '--app-id', '777', '--repo', 'vendetta-corp/other',
                             '--github-api', github.url, '--', python, scripts / 'mark.py', world.root / 'ran')
            assert missing['code'] != 0 and 'installed on the repository' in missing['stderr'], world.redact(missing)
            assert not (world.root / 'ran').exists(), 'a command ran without its token'
        world.check('exec --github-app mints an installation token with the App key; only the token, '
                    'redacted, reaches the command; an App not installed runs nothing', github_app)

        def save_over_a_restart():
            world.reset()
            world.policy(agent_vaults=['test://Agents'], save_vaults=['test://Agents'])
            # The worker restarts while the command runs.
            source.write_text(RESTARTED)
            runs.unlink(missing_ok=True)
            until = world.root / 'mint-until'
            running = a1.start([BINARY, 'secret', *mint('Restarted', '--vault', 'Agents', until=until)])
            wait(runs.exists, 'the command did not run')
            world.restart()
            a1.listed()
            until.write_text('')
            result = a1.finish(running)
            clean(result)
            assert result['code'] == 0 and 'test://Agents/Restarted' in result['stdout'], result
            # It restarts with the save under way: saved or not, the value is kept, never sent again.
            source.write_text(HELD)
            runs.unlink()
            sent = len(fake.calls(world.vault, 'save'))
            until.unlink()
            running = a1.start([BINARY, 'secret', *mint('Held', '--vault', 'Agents', until=until)])
            wait(runs.exists, 'the command did not run')
            (world.vault / 'hold_save').write_text('')
            until.write_text('')
            wait(lambda: len(fake.calls(world.vault, 'save')) > sent, 'the save did not reach the provider')
            world.stop()
            (world.vault / 'hold_save').unlink()
            world.start()
            result = a1.finish(running)
            request = kept_request(result)
            assert 'search before saving it again' in result['stderr'], result
            assert 'stopping this command loses the value' in result['stderr'], result
            assert len(fake.calls(world.vault, 'save')) == sent + 1, 'the save was sent twice'
            result = a1.cli(*mint('Held', '--vault', 'Agents', '--request', request))
            clean(result)
            assert result['code'] == 0 and runs.read_text().count('ran') == 1, result
            assert fake.calls(world.vault, 'save')[-1]['args']['fields']['password']['sha256'] == sha(HELD)
        world.check('a worker that restarts during a save loses no value', save_over_a_restart)

        def save_as_the_worker_starts():
            world.reset()
            world.policy(agent_vaults=['test://Agents'], save_vaults=['test://Agents'])
            socket, said = world.root / 'tmux.sock', world.root / 'said'
            a1_key = a1.key
            # A plugin's command only the owner may run.
            remove = ('plugin_call', {'plugin': 'apps', 'action': 'source_remove', 'args': {'name': 'none'}})
            pane = world.agent('pane', 'alpha', tmux=socket)
            # In a terminal the config does not name, it is an agent the worker never lists.
            caller = pane.call('caller_identity')
            assert caller['owner'] is False and caller['conversation_key'] is None, caller
            refused = pane.call('assign_agents', {'manager': a1.key, 'members': [a1.key]}, error=True)
            assert 'does not list the agent' in refused, refused
            world.stop()
            # Its terminal and an outside agent's harness, never declared before, come late.
            held = [world.root / 'held-codex', world.root / 'held-tmux']
            for hold in held:
                hold.write_text('')
            late = lambda name, hold: 'command = ' + json.dumps(
                ['sh', '-c', f'while [ -e {hold} ]; do sleep .05; done; exec {BINARY.parent / name}'])
            world.write_config(fake.table(other, 'other-secrets', 'other') + owned_worker.tmux_table(socket)
                               + late('vendetta-terminal-tmux', held[1]) + '\n[plugins.harness-codex]\n'
                               + late('vendetta-harness-codex', held[0]) + '\n[plugins.apps]\n')
            kept = list(world.state.rglob('harnesses/*codex*'))
            assert kept, 'no declaration of the harness was kept'
            for declaration in kept:
                declaration.unlink()
            control = owned_worker.control_socket(world.env)
            control.unlink(missing_ok=True)
            world.env['VENDETTA_TEST_WORKER_STARTING_MS'] = '60000'
            with ThreadPoolExecutor() as pool:
                started = pool.submit(world.start)
                try:
                    wait(lambda: started.done() or control.exists(), 'the worker did not start')
                    running = pane.start(['sh', '-c', f'exec "$@" 2> {said}', 'sh', BINARY, 'secret', 'save',
                                          '--vault', 'Agents', '--title', 'Pane'], stdin=PIPED)
                    wait(lambda: said.exists() and 'worker is starting' in said.read_text(),
                         'the save did not say the worker is starting')
                    # Whoever it cannot place yet hears the same, from every owner-only method.
                    for method, params in (('secret_policy', {}), ('set_managers', {'agent': 'a', 'managers': []})):
                        refused = a1.call(method, params, error=True)
                        assert refused.startswith('worker_starting: '), refused
                    owner = pool.submit(world.cli, 'requests')
                    # Its harness known and listed, an agent in a terminal not found yet still waits.
                    watcher = owned_worker.Control(world.env, 'secrets-test-scans')
                    watcher.call('subscribe', {'topics': ['agents']})
                    events = teams.Events(watcher)
                    events.drain()
                    held[0].unlink()
                    wait(lambda: a1.call('secret_policy', error=True).startswith('owner_only: '),
                         'the harness was not known')
                    events.expect('agents', 60)
                    watcher.close()
                    for method, params in (('secret_policy', {}), ('caller_identity', {}), remove,
                                           ('delete_agent', {'agent': a1_key}),
                                           ('acknowledge_members', {'agents': [a1_key]}),
                                           ('release_agents', {'agents': [a1_key]})):
                        refused = pane.call(method, params, error=True)
                        assert refused.startswith('worker_starting: '), (method, refused)
                finally:
                    for hold in held:
                        hold.unlink(missing_ok=True)
                started.result(60)
                del world.env['VENDETTA_TEST_WORKER_STARTING_MS']
                assert owner.result(60).returncode == 0, owner.result()
            result = pane.finish(running)
            clean({**result, 'stderr': said.read_text()})
            assert result['code'] == 0 and 'test://Agents/Pane' in result['stdout'], (result, said.read_text())
            assert said.read_text().count('Waiting up to') == 1, said.read_text()
            assert [call['args']['title'] for call in fake.calls(world.vault, 'save')].count('Pane') == 1
            a1.listed()
            assert a1.call('secret_policy', error=True).startswith('owner_only: ')
            caller = pane.call('caller_identity')
            assert caller['owner'] is False and caller['conversation_key'] == pane.key, caller
            wait(lambda: 'Only the owner removes a source' in pane.call(*remove, error=True),
                 'the apps plugin did not refuse the agent')
            assert 'Only the owner' not in world.owner(*remove, error=True)
        world.check('a save as the worker starts waits for its agent to be known, and is made once; '
                    "the owner's command waits too", save_as_the_worker_starts)

        def nothing_kept():
            assert world.leaks({**NEW, 'app-token': APP_TOKEN}) == [], world.leaks(NEW)
            assert not list(secrets_dir.glob('exec-*')), 'an exec folder was left'
        world.check('no value is kept in the state, the runtime folder, or logs', nothing_kept)
        code = world.summary()
    finally:
        world.close()
    sys.exit(code)


if __name__ == '__main__':
    main()
