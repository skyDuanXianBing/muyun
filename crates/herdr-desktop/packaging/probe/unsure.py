#!/usr/bin/env python3
"""Real named server + isolated WK. Never use the installed session or agent."""
import contextlib
import json
from pathlib import Path
import select
import subprocess as sp
import sys
import tempfile
import time

from control import DRIVER, Fixture, stop, wait_until


def check(bundle, target, case):
    with tempfile.TemporaryDirectory(prefix='ma-', dir='/var/tmp') as tmp, contextlib.ExitStack() as cleanup:
        root = Path(tmp).resolve()
        r = Fixture(root, bundle, target, cleanup)
        (root/'driver').write_text(DRIVER)
        r.start()
        r.populate(1)
        wid = r.snapshot()['workspaces'][0]['workspace_id']

        def launch():
            child = sp.Popen([r.probe], env={**r.env, 'MUYUN_PROBE_SOCKET': str(r.sock)},
                             stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.DEVNULL, text=True)
            cleanup.callback(stop, child)
            return child

        def cmd(**command):
            print(json.dumps(command), file=app.stdin, flush=True)
            assert select.select([app.stdout], [], [], 15)[0], 'no response'
            return json.loads(app.stdout.readline())

        def call(method, **params):
            body = json.dumps(dict(method=method, params=params))
            reply = cmd(js='window.webkit.messageHandlers.host.postMessage('+body+')')
            assert reply.get('ok'), (method, reply.get('error', {}).get('code'))
            return reply['result']

        app = launch()
        wait_until(lambda: cmd(js="!!document.querySelector('.agent')"), 'agent absent', 15)
        sid = call('history.list', projectId=wid, limit=5)['items'][0]['id']
        message = call('session.open', sessionId=sid, limit=5)['messages'][-1]
        # Use a real reader ID except in the rewritten-record case. That
        # fixture contains matching text but neither a marker nor a timestamp.
        after = 'missing' if case == 'unknown' else message['id']
        text = 'fixture' if case == 'unknown' else 'pending'
        if case == 'unknown':
            assert not message.get('ts')
        unsure = dict(at=int(time.time()*1000), images=0, after=after)
        call('draft.set', sessionId=sid, text=text, unsure=unsure)
        assert call('draft.get', sessionId=sid)['draft']['unsure'] == unsure
        assert cmd(quit=True)['ok'] and app.wait(5) == 0
        if case == 'sent':
            record = dict(type='message', id='two', parentId='one', message=dict(role='user', content=text))
            with r.record.open('a') as f:
                f.write(json.dumps(record)+'\n')
        original = r.record.read_bytes()
        app = launch()
        wait_until(lambda: cmd(js="!!document.querySelector('.agent')"), 'agent absent', 15)
        cmd(js="document.querySelector('.agent').click()")
        wait_until(lambda: cmd(js="!!document.querySelector('#input:enabled')"), 'input absent', 12)

        def warning():
            return cmd(js="!!document.querySelector('#dockNote')?.textContent.includes('上次不确定是否发出')")

        if case == 'sent':
            wait_until(lambda: not call('draft.get', sessionId=sid).get('draft'), 'confirmed draft retained')
            assert not warning()
            assert cmd(js="document.querySelector('#input').value.length") == 0
        else:
            wait_until(warning, 'missing uncertainty warning')
            assert cmd(js="document.querySelector('#input').value") == text
            assert call('draft.get', sessionId=sid)['draft']['unsure'] == unsure
        assert cmd(quit=True)['ok'] and app.wait(5) == 0
        assert not (root/'paste-test').exists() and not (root/'enter-test').exists()
        assert original == r.record.read_bytes()
        print(f'restart: {case} passed, no resend', flush=True)


if __name__ == '__main__':
    bundle, target = (Path(s).resolve() for s in sys.argv[1:3])
    for case in sys.argv[3:] or ('sent', 'absent', 'unknown'):
        check(bundle, target, case)
