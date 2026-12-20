#!/usr/bin/env python3
"""Two stand-in plugins for tests/worker_local_secrets.py, told apart by NAME.

`owner` calls plugin_secret_save, plugin_secret_update and plugin_secret_read on its worker's
control socket, then writes what happened (never a value) to RESULTS/owner.json. `peer` waits for
that file and then tries the owner's item: it must be refused every way, and may keep an item of
its own. Its result goes to RESULTS/peer.json.

Usage: plugin_secrets_peers.py NAME VALUES.json RESULTS_DIR
"""
import json
import os
import socket
import sys
import time
from pathlib import Path

name, values, results = sys.argv[1], json.load(open(sys.argv[2])), Path(sys.argv[3])
reference = 'local://MCP/brave'


class Host:
    def __init__(self):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.connect(os.environ['VENDETTA_CONTROL_SOCKET'])
        self.file = self.sock.makefile('rw')
        self.number = 0
        self.call('hello', {'plugin': name, 'protocol': 1})

    def call(self, method, params):
        self.number += 1
        self.file.write(json.dumps({'type': 'request', 'id': self.number, 'method': method, 'params': params}) + '\n')
        self.file.flush()
        while True:
            frame = json.loads(self.file.readline())
            if frame.get('type') == 'response' and frame['id'] == self.number:
                return frame


def code(frame):
    return (frame.get('error') or '').split(':')[0] or None


def finish(done):
    path = results / f'{name}.json'
    path.with_suffix('.tmp').write_text(json.dumps(done))
    path.with_suffix('.tmp').rename(path)
    while True:
        time.sleep(60)


host = Host()
done = {}
if name == 'owner':
    saved = host.call('plugin_secret_save', {'vault': 'local://MCP', 'title': 'brave',
                                             'fields': {'access_token': values['first'], 'refresh_token': 'r-1'},
                                             'reason': 'stand-in login'})
    done['saved'] = saved.get('result', {}).get('reference') or code(saved)
    done['update'] = code(host.call('plugin_secret_update', {'reference': reference,
                                                              'fields': {'access_token': values['second']}}))
    read = host.call('plugin_secret_read', {'reference': reference + '/access_token'})
    done['read_after_update'] = read.get('result', {}).get('value') == values['second']
    done['second_save'] = code(host.call('plugin_secret_save', {'vault': 'local://MCP', 'title': 'brave',
                                                                'fields': {'access_token': 'x'}}))
else:
    while not (results / 'owner.json').exists():
        time.sleep(.1)
    done['update'] = code(host.call('plugin_secret_update', {'reference': reference,
                                                              'fields': {'access_token': 'pp-fixture-hijack-Qm71xB2c'}}))
    read = host.call('plugin_secret_read', {'reference': reference + '/access_token'})
    done['read'] = code(read) or ('leaked' if read.get('result', {}).get('value') else 'empty')
    done['save_same_title'] = code(host.call('plugin_secret_save', {'vault': 'local://MCP', 'title': 'brave',
                                                                    'fields': {'access_token': 'x'}}))
    own = host.call('plugin_secret_save', {'vault': 'local://MCP', 'title': 'mine', 'fields': {'access_token': 'y'}})
    done['own_save'] = own.get('result', {}).get('reference') or code(own)
    done['own_read'] = host.call('plugin_secret_read', {'reference': 'local://MCP/mine/access_token'}) \
        .get('result', {}).get('value') == 'y'
    done['peer_reads_owner_after_own'] = code(host.call('plugin_secret_update', {
        'reference': reference, 'fields': {'refresh_token': 'z'}}))
finish(done)
