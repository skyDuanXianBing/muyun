#!/usr/bin/env python3
"""Real named server + isolated WK. Never use the installed session or agent."""
import contextlib
import json
from pathlib import Path
import select
import subprocess as sp
import sys
import tempfile

from control import DRIVER, Fixture, stop, wait_until


def main(bundle, target):
    with tempfile.TemporaryDirectory(prefix='ma-', dir='/var/tmp') as tmp, contextlib.ExitStack() as cleanup:
        root = Path(tmp).resolve()
        r = Fixture(root, bundle, target, cleanup)
        (root/'driver').write_text(DRIVER)
        r.start()
        r.populate(1)
        wid = r.snapshot()['workspaces'][0]['workspace_id']
        original = r.record.read_bytes()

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

        def archived():
            page = call('history.list', projectId=wid, limit=5)
            assert page['total'] == 0 and page['archivedTotal'] == 1
            assert call('history.archived', limit=5)['items'][0]['id'] == sid
            row = call('history.search', query='fixture')['sessions'][0]
            assert row['id'] == sid and row['archived'] is True

        app = launch()
        wait_until(lambda: cmd(js="!!document.querySelector('.agent')"), 'agent absent', 15)
        sid = call('history.list', projectId=wid, limit=5)['items'][0]['id']
        ticket = call('session.endInfo', sessionId=sid)['ticket']
        assert call('session.end', sessionId=sid, ticket=ticket, confirm=True)['ok']
        call('session.mark', sessionId=sid, archived=True)
        archived()
        assert cmd(quit=True)['ok'] and app.wait(5) == 0
        app = launch()
        wait_until(lambda: cmd(js="!!document.querySelector('[data-proj]')"), 'project absent', 15)
        archived()
        assert not call('session.markMany', sessionIds=[sid], archived=False)['failed']
        row = call('history.list', projectId=wid, limit=5)['items'][0]
        assert row['id'] == sid and not row.get('archived') and not row.get('live')
        assert not call('history.search', query='fixture')['sessions'][0].get('archived')
        assert not r.snapshot()['agents'] and r.record.read_bytes() == original
        assert cmd(quit=True)['ok'] and app.wait(5) == 0
        print('end → immediate archive → search flag → restart → unarchive without resume passed')


if __name__ == '__main__':
    main(*(Path(s).resolve() for s in sys.argv[1:]))
