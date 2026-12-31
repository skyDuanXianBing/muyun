#!/usr/bin/env python3
"""A real WebKit bridge, disposable repository, daemon and attached TUI only."""
import contextlib
import json
import select
import subprocess as sp
import sys
import tempfile
import time
from pathlib import Path

from control import Fixture, front, stop, wait_until


def main(bundle, target):
    with tempfile.TemporaryDirectory(prefix='mb-',dir='/var/tmp') as tmp, contextlib.ExitStack() as cleanup:
        root=Path(tmp).resolve()
        r=Fixture(root,bundle,target,cleanup)
        with (r.config/'config.toml').open('a') as f:
            f.write('[worktrees]\ndirectory = "' + str(root/'copies') + '"\n')
        def git(*args):
            sp.run(['/usr/bin/git', *args], cwd=r.project, env=r.env, check=True,
                   stdout=sp.DEVNULL, stderr=sp.DEVNULL)
        git('init','-b','main')
        git('-c','user.name=Fixture','-c','user.email=fixture@example.invalid','commit','--allow-empty','-m','fixture')
        r.start()
        r.populate(1)
        r.client()
        time.sleep(.5)
        initial=r.snapshot()
        focus=initial['focused_pane_id']
        a=initial['workspaces'][0]['workspace_id']
        b=r.api('workspace.create',cwd=str(root),focus=False,label='second')['workspace']['workspace_id']
        original=front()
        process=sp.Popen([r.probe],env={**r.env,'MUYUN_PROBE_SOCKET':str(r.sock)},stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.DEVNULL,text=True)
        cleanup.callback(stop,process)
        def cmd(**data):
            print(json.dumps(data),file=process.stdin,flush=True)
            assert select.select([process.stdout],[],[],15)[0], 'no reply'
            return json.loads(process.stdout.readline())
        def call(method,project=a,expect=None,**args):
            body=json.dumps(dict(method=method,params=dict(projectId=project,**args)))
            result=cmd(js='window.webkit.messageHandlers.host.postMessage('+body+')')
            assert result.get('ok')==(expect is None),(method,result.get('error',{}).get('code'),expect)
            if expect:
                assert result['error']['code']==expect,(method,result['error']['code'],expect)
                return
            return result['result']
        wait_until(lambda:cmd(js="!!document.querySelector('.agent')") is True,'missing session',10)
        call('project.close',expect='needs_confirm')
        call('project.close',confirm=1,expect='needs_confirm')
        call('project.openIn',app='arbitrary',expect='unsupported')
        call('project.rename',name='项目 一')
        assert r.snapshot()['workspaces'][0]['label']=='项目 一'
        call('project.move',project=b,before=a)
        assert r.snapshot()['workspaces'][0]['workspace_id']==b
        call('project.newTab')
        assert len([t for t in r.snapshot()['tabs'] if t['workspace_id']==a])==2
        assert r.snapshot()['focused_pane_id']==focus
        print('workspace rename, order, tab, focus, refusal passed',flush=True)
        call('worktree.open',path=str(root),expect='not_found')
        call('worktree.create',branch='--help',expect='name_invalid')
        created=call('worktree.create',branch='probe-branch')['projectId']
        checkout=next(Path(w['path']) for w in call('worktree.list')['items'] if w.get('projectId')==created)
        assert checkout.is_relative_to(root) and checkout!=r.project and checkout.is_dir()
        call('project.close',project=created,confirm=True)
        assert checkout.is_dir()
        opened=call('worktree.open',path=str(checkout))['projectId']
        call('worktree.remove',project=opened,expect='needs_confirm')
        call('worktree.remove',project=opened,confirm=True,force=True,expect='needs_confirm')
        (checkout/'dirty').write_text('fixture')
        call('worktree.remove',project=opened,confirm=True,expect='worktree_dirty')
        assert (checkout/'dirty').is_file()
        call('worktree.remove',project=opened,confirm=True,force=True)
        assert not checkout.exists() and r.project.is_dir()
        call('project.close',project=b,confirm=True)
        assert r.snapshot()['focused_pane_id']==focus and front()==original
        assert cmd(quit=True)=={'ok':True}
        assert process.wait(5)==0
        print('worktree list/create/close/reopen/dirty/force; project close passed')


if __name__=='__main__':
    main(*(Path(s).resolve() for s in sys.argv[1:]))
