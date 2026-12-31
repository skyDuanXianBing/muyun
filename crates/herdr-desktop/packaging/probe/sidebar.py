#!/usr/bin/env python3
"""Exercise only the disposable WK + TUI + server fixture and synthetic history."""
import contextlib
import json
from pathlib import Path
import select
import subprocess as sp
import sys
import tempfile
import time
import fcntl
import os
import pty
import re
import struct
import termios
import threading
from control import Fixture, stop, wait_until


def main(bundle, target):
    with tempfile.TemporaryDirectory(prefix='ms-', dir='/var/tmp') as tmp, contextlib.ExitStack() as cleanup:
        home = Path(tmp).resolve()
        r = Fixture(home, bundle, target, cleanup)
        r.start()
        r.populate(1)
        initial = r.snapshot()
        wid = initial['workspaces'][0]['workspace_id']
        child = sp.Popen([r.probe], env={**r.env, 'MUYUN_PROBE_SOCKET': str(r.sock)},
                         stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.DEVNULL, text=True)
        cleanup.callback(stop, child)

        def cmd(**data):
            print(json.dumps(data), file=child.stdin, flush=True)
            assert select.select([child.stdout], [], [], 20)[0], 'no reply'
            return json.loads(child.stdout.readline())

        def call(method, expect=None, **params):
            body = json.dumps(dict(method=method, params=params))
            reply = cmd(js='window.webkit.messageHandlers.host.postMessage('+body+')')
            assert reply.get('ok') == (expect is None), (method, reply.get('error'), expect)
            if expect:
                assert reply['error']['code'] == expect
                return
            return reply['result']

        def tags():
            files = list((home/'state/herdr/client-shell').glob('local-*.json'))
            if not files:
                return {}
            assert len(files) == 1, files
            return json.loads(files[0].read_text())

        wait_until(lambda: cmd(js="!!document.querySelector('.agent')") is True, 'missing agent', 15)
        settings=call('notify.get')
        assert all(settings[k] is False for k in ['done','waiting','title','badge'])
        assert call('notify.set',title=True)['title']
        assert call('notify.set',title=False)['title'] is False
        call('notify.set',done=1,expect='denied')
        r.api('pane.report_agent',pane_id=r.pane,source='herdr:pi',agent='pi',
              state='blocked',agent_session_path=str(r.record),seq=3)
        wait_until(lambda:cmd(js="!!document.querySelector('.agent-row.unread')") is True,'missing automatic unread',12)
        r.api('pane.report_agent',pane_id=r.pane,source='herdr:pi',agent='pi',
              state='idle',agent_session_path=str(r.record),seq=4)
        print('notify defaults, isolated preferences and waiting→unread passed',flush=True)
        assert not call('folder.dropped', paths=[str(home)])['folders']
        alias = Path(cmd(testConfig=True)['path'])
        assert alias.parent == Path('/private/tmp') and alias.name.startswith('my-probe-')
        assert (alias/'herdr/herdr.sock').resolve() == r.sock
        (alias/'herdr/herdr-client.sock').symlink_to(r.sock.with_name('herdr-client.sock'))
        (alias/'herdr/config.toml').write_text((r.config/'config.toml').read_text())
        master, slave = pty.openpty()
        cleanup.callback(os.close,master)
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH',40,140,0,0))
        tui = sp.Popen([r.cli,'client'], env={**r.env,'XDG_CONFIG_HOME':str(alias)},
                       stdin=slave,stdout=slave,stderr=sp.DEVNULL,start_new_session=True)
        os.close(slave)
        cleanup.callback(stop,tui)
        screen = bytearray()
        def capture():
            try:
                while data := os.read(master,65536):
                    screen.extend(data)
            except OSError:
                pass
        threading.Thread(target=capture,daemon=True).start()
        wait_until(lambda:b'spaces' in screen,'no alias client')
        cmd(js="document.querySelector('#addBtn').click()")
        cmd(js="document.querySelector('#pop [data-do=add-tag]').click()")
        wait_until(lambda:cmd(js="!!document.querySelector('#ask [name=name]')") is True,'missing group form')
        cmd(js="""(()=>{const d=document.querySelector('#ask'); d.querySelector('[name=name]').value='空组';d.querySelector('[value=blue]').click();d.querySelector('[value=yes]').click()})()""")
        wait_until(lambda:tags().get('color_group_order')==['blue'],'empty group did not persist')
        wait_until(lambda:cmd(js="document.querySelector('[data-key=t-blue]')?.textContent.includes('空组')") is True,'missing empty group')
        call('tag.create', tagId='red', name='第二组')
        call('tag.move', tagId='red', before='blue')
        call('tag.recolor', tagId='blue', to='orange')
        call('tag.delete', tagId='orange', expect='needs_confirm')
        assert tags()['color_group_order'] == ['red', 'orange']
        def output(offset):
            return re.sub(rb'\x1b\[[0-9;?]*[a-zA-Z]',b'',screen[offset:])
        wait_until(lambda:'第二组'.encode() in output(0), 'TUI did not receive empty groups')
        time.sleep(1.1)
        pos=screen.rfind('第二组'[0].encode())
        row=int(re.findall(rb'\x1b\[(\d+);\d+H',screen[:pos])[-1])
        for i in range(10):
            name=f'Sync-{i}-'+chr(65+i)*4
            offset=len(screen)
            call('tag.rename', tagId='red', name=name)
            wait_until(lambda:(chr(65+i)*4).encode() in output(offset), 'TUI stale after rename')
            os.write(master,f'\x1b[<0;7;{row}M\x1b[<0;7;{row}m'.encode())
            wait_until(lambda:('red' in tags().get('collapsed_color_groups',[]))==(i%2==0), 'TUI click did not persist')
            assert tags()['workspace_color_names']['red'] == name
        print('real WK group form and ten alternating same-key TUI/WK updates passed', flush=True)
        # Right click the project name, choose Color... then Red.
        pos=screen.rfind("📁".encode())
        assert pos>0
        project_row=int(re.findall(rb'\x1b\[(\d+);\d+H',screen[:pos])[-1])
        os.write(master,f'\x1b[<2;9;{project_row}M\x1b[<2;9;{project_row}m'.encode())
        wait_until(lambda:b'Color...' in output(0),'missing TUI color action')
        os.write(master,b'\x1b[B'*5+b'\r')
        wait_until(lambda:b'No color' in output(0),'missing TUI palette')
        os.write(master,b'\x1b[A'*13+b'\r')
        wait_until(lambda:tags().get('workspace_colors',{}).get(wid)=='red','TUI did not set red')
        wait_until(lambda:cmd(js="document.querySelector('[data-key=t-red] .n')?.textContent") == '1','WK did not see TUI membership',14)
        cmd(js="""(()=>{const t=document.querySelector('[data-key=t-red]');if(t.ariaExpanded!=='true')t.click()})()""")
        wait_until(lambda:cmd(js=f"document.querySelector('[data-proj={wid}]')?.dataset.tag")== 'red','wrong WK project')
        print('TUI color menu -> WK project group passed',flush=True)
        sid = call('history.list', projectId=wid, limit=5)['items'][0]['id']
        call('session.rename', sessionId=sid, title='我的测试标题')
        assert call('history.search', query='我的测试标题')['sessions'][0]['id'] == sid
        call('session.mark', sessionId=sid, hidden=True, expect='unsupported')
        call('session.markMany', sessionIds=[sid], pinned=True, archived=True)
        assert call('history.list', projectId=wid, limit=5)['total'] == 0
        assert call('history.archived', limit=5)['items'][0]['pinned']
        call('session.mark', sessionId=sid, archived=False)
        assert not call('history.list', projectId=wid, limit=5, filter={'states':['ended']})['items']
        print('session rename/search, running-hide refusal, archive, filter passed', flush=True)
        root = home/'new'
        root.mkdir()
        (root/'.git').mkdir()
        sub = root/'special name'
        sub.mkdir()
        items = call('project.add', paths=[str(sub), str(sub), str(root/'absent')], tagId='orange')['items']
        assert items[1]['existed'] and items[0]['projectId'] == items[1]['projectId'] and 'code' in items[2], items
        project = items[0]['projectId']
        second = call('project.create', name='second', parent=str(home), git=True)['projectId']
        assert (home/'second/.git').is_dir()
        call('project.create', name='second', parent=str(home), expect='target_exists')
        call('project.moveMany', projectIds=[project,second], tagId='red')
        call('project.rename', projectId=project, name='保留名称')
        call('project.remove', projectIds=[project], expect='needs_confirm')
        undo = call('project.remove', projectIds=[project], confirm=True)['undoId']
        assert sub.is_dir() and call('project.removed', limit=5)['items'][0]['path'] == str(sub)
        new = call('project.restore', undoId=undo)['items'][0]['projectId']
        assert tags()['workspace_colors'][new] == 'red'
        rows = r.snapshot()['workspaces']
        assert rows[1]['workspace_id'] == new and rows[1]['label'] == '保留名称' and rows[2]['workspace_id'] == second
        assert not call('project.removed', limit=5)['items']
        call('tag.delete', tagId='red', confirm=True)
        assert new not in tags().get('workspace_colors',{}) and len(r.snapshot()['workspaces']) == 3
        assert r.snapshot()['focused_pane_id'] == initial['focused_pane_id']
        print('add, deduplicate, create, batch, remove and undo order/name/group passed', flush=True)
        repo=home/'second'
        (repo/'hello').write_text('local clone')
        def git(*args):
            sp.run(['/usr/bin/git', *args], cwd=repo, env=r.env, check=True,
                   stdout=sp.DEVNULL, stderr=sp.DEVNULL)
        git('add','hello')
        git('-c','user.name=Fixture','-c','user.email=fixture@example.invalid','commit','-m','test')
        call('clone.start', name='blocked', parent=str(home), url='https://user:secret@invalid/repo',expect='url_has_password')
        call('clone.start', name='copy', parent=str(home), url=str(repo))
        wait_until(lambda:any(w['label']=='copy' for w in r.snapshot()['workspaces']),'local checkout not admitted',12)
        assert (home/'copy/hello').read_text()=='local clone'
        assert not list(home.glob('.muyun-clone-*'))
        print('local Git clone and password rejection passed',flush=True)
        assert cmd(quit=True) == {'ok':True}
        assert child.wait(5) == 0


if __name__ == '__main__':
    main(*(Path(s).resolve() for s in sys.argv[1:]))
