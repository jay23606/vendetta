#!/usr/bin/env python3
"""A stand-in coordinator plugin for tests/coordinator_local_secrets.py: it calls the
plugin_secret_* methods on its control socket and writes what happened (never a value)
to RESULTS/NAME.json, `first` on a new coordinator and `second` after a restart.

Usage: plugin_secrets_stub.py VALUES.json RESULTS_DIR
"""
import json
import os
import socket
import sys
import time

values = json.load(open(sys.argv[1]))
results = sys.argv[2]
reference = 'local://MCP/brave'


class Host:
    def __init__(self):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.connect(os.environ['VENDETTA_CONTROL_SOCKET'])
        self.file = self.sock.makefile('rw')
        self.number = 0
        self.call('hello', {'plugin': 'tools', 'protocol': 1})

    def call(self, method, params):
        self.number += 1
        self.file.write(json.dumps({'type': 'request', 'id': self.number, 'method': method, 'params': params}) + '\n')
        self.file.flush()
        while True:
            frame = json.loads(self.file.readline())
            if frame.get('type') == 'response' and frame['id'] == self.number:
                return frame


def code(frame):
    """The error's code, or None."""
    return (frame.get('error') or '').split(':')[0] or None


def main():
    host = Host()
    done = {}
    saved = host.call('plugin_secret_save', {'vault': 'local://MCP', 'title': 'brave',
                                             'fields': {'access_token': values['first'], 'refresh_token': 'r-1'},
                                             'reason': 'stand-in login'})
    first_run = 'error' not in saved
    name = 'first' if first_run else 'second'
    if first_run:
        done['saved'] = saved['result']['reference']
        updated = host.call('plugin_secret_update', {'reference': reference, 'fields': {'access_token': values['second']}})
        assert 'error' not in updated, updated
        read = host.call('plugin_secret_read', {'reference': reference + '/access_token'})
        done['read_after_update'] = read.get('result', {}).get('value') == values['second']
        done['pass_vault'] = code(host.call('plugin_secret_save', {'vault': 'pass://Vendetta', 'title': 'x',
                                                                   'fields': {'t': '1'}}))
        done['undeclared_read'] = code(host.call('plugin_secret_read', {'reference': 'local://Other/none'}))
    else:
        read = host.call('plugin_secret_read', {'reference': reference + '/access_token'})
        done['read_after_restart'] = read.get('result', {}).get('value') == values['second']
    done['second_save'] = code(host.call('plugin_secret_save', {'vault': 'local://MCP', 'title': 'brave',
                                                                'fields': {'access_token': 'x'}}))
    with open(f'{results}/{name}.json.tmp', 'w') as out:
        json.dump(done, out)
    os.rename(f'{results}/{name}.json.tmp', f'{results}/{name}.json')
    while True:
        time.sleep(60)


main()
