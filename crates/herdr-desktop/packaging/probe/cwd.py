#!/usr/bin/env python3
"""Synthetic history ownership, using a private HOME and no real credentials."""
import json
import contextlib
import select
from pathlib import Path
import subprocess as sp
import sys
import tempfile


def git(root,env,*args):
    sp.run(['/usr/bin/git',*args],cwd=root,env=env,check=True,stdout=sp.DEVNULL,stderr=sp.DEVNULL)


def fixture(home):
    env=dict(HOME=str(home),PATH='/usr/bin:/bin',GIT_CONFIG_NOSYSTEM='1',XDG_CONFIG_HOME=str(home/'config'),
             XDG_STATE_HOME=str(home/'state'),XDG_RUNTIME_DIR=str(home/'run'),SHELL='/bin/sh',TERM='xterm-256color')
    repo=home/'repo'
    repo.mkdir()
    git(repo,env,'init','-b','main')
    git(repo,env,'-c','user.name=fixture','-c','user.email=probe@example.invalid','commit','--allow-empty','-m','base')
    linked=home/'worktree'
    git(repo,env,'worktree','add','-b','side',str(linked))
    folders={'plain':home/'plain','repo':repo,'child':repo/'sub','deep':repo/'sub/nested',
             'sibling':repo/'other','worktree':linked,'alias':home/'alias'}
    for name,path in folders.items():
        if name!='alias':
            path.mkdir(exist_ok=True)
    folders['alias'].symlink_to(repo/'via',target_is_directory=True)
    (repo/'via').mkdir()
    return env,folders


def baseline(cli,old):
    with tempfile.TemporaryDirectory(prefix='mh-',dir='/var/tmp') as temp:
        home=Path(temp).resolve()
        env,folders=fixture(home)
        dest=home/'.pi/agent/sessions/fixture'
        dest.mkdir(parents=True)
        for name,cwd in folders.items():
            rows=[dict(type='session',version=3,id='session-'+name,cwd=str(cwd)),
                  dict(type='message',id='one',parentId=None,message=dict(role='user',content='hello-'+name))]
            (dest/(name+'.jsonl')).write_text(''.join(json.dumps(row)+'\n' for row in rows))
        # Older hosts supply only the nearest checkout root, even for sibling folders.
        def project(name):
            path=folders[name].resolve()
            checkout=next((p for p in [path,*path.parents] if (p/'.git').exists()),path)
            return dict(name=name,id=name,path=str(checkout if old else path))
        if not old:
            # Repeat the very same fixture against the server path used by the TUI.
            from runtime import Runtime, wait_until
            with contextlib.ExitStack() as cleanup:
                runtime=home/'runtime'
                runtime.mkdir()
                r=Runtime(runtime,Path(sys.argv[2]).resolve(),Path(sys.argv[3]).resolve(),cleanup)
                r.env.update(HOME=str(home),PATH=env['PATH'])
                r.start()
                ids={k:r.api("workspace.create",cwd=str(v),focus=False)['workspace']['workspace_id'] for k,v in folders.items()}
                def count(name):
                    items=r.api('history.list',workspace_id=ids[name],limit=25)
                    return len(items['items'])
                def verify(label,wanted):
                    last={}
                    def poll():
                        last.update({k:count(k) for k in wanted})
                        return last==wanted
                    try:
                        wait_until(poll,label,12)
                    finally:
                        print('server',label,last,flush=True)
                verify('all',{k:1 for k in ids})
                r.api('workspace.close',workspace_id=ids.pop('deep'))
                verify('remove-deep',{k:2 if k=='child' else 1 for k in ids})
                for name in ['repo','sibling','alias']:
                    r.api('workspace.close',workspace_id=ids.pop(name))
                verify('single-subproject',{'child':5})
        with sp.Popen([cli,'--session','desktop-probe-cwd','desktop-reader'],stdin=sp.PIPE,stdout=sp.PIPE,
                      stderr=sp.DEVNULL,cwd=home,env=env,text=True) as reader:
            def call(method,**params):
                print(json.dumps(dict(id='test',method=method,params=params)),file=reader.stdin,flush=True)
                while True:
                    reply=json.loads(reader.stdout.readline())
                    if reply.get('id')=='test':
                        assert reply['ok'],(method,reply.get('error',{}).get('code'))
                        return reply['result']
            def inventory(group,ids):
                call('projects.set',projects=[project(n) for n in ids])
                rows={n:call('history.list',projectId=n,limit=25)['items'] for n in ids}
                all_ids=[r['id'] for items in rows.values() for r in items]
                print(group,{n:len(items) for n,items in rows.items()},'unique',len(set(all_ids)),'repeated',len(all_ids)-len(set(all_ids)),flush=True)
                if not old:
                    assert len(all_ids)==len(set(all_ids))
                return rows,set(all_ids)
            rows,all_ids=inventory('all',list(folders))
            if not old:
                assert len(all_ids)==7 and all(len(items)==1 for items in rows.values())
            after,remaining=inventory('remove-deep',[n for n in folders if n!='deep'])
            assert remaining==all_ids
            if not old:
                assert {v['id'] for v in after['child']}=={rows['child'][0]['id'],rows['deep'][0]['id']}
            alone,ids=inventory('single-subproject',['child'])
            assert len(ids)==5
            reader.stdin.close()
            assert reader.wait(5)==0


def window(bundle,target):
    from create import prepare, Fixture, DRIVER, TEXT
    from runtime import wait_until, stop
    with tempfile.TemporaryDirectory(prefix='mw-',dir='/var/tmp') as temp,contextlib.ExitStack() as cleanup:
        home=Path(temp).resolve()
        r=Fixture(home,bundle,target,cleanup)
        env,folders=fixture(home)
        prepare(r,target)
        (home/'driver').write_text(DRIVER.replace("root/'fixture'","Path((root/'expected').read_text()).resolve()"))
        with (home/'.zshrc').open('a') as f:
            f.write('builtin cd /\n')
        r.start()
        ids={k:r.api("workspace.create",cwd=str(v),focus=False)['workspace']['workspace_id'] for k,v in folders.items()}
        r.client()
        proc=sp.Popen([r.probe],env={**r.env,'MUYUN_PROBE_SOCKET':str(r.sock)},stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.DEVNULL,text=True)
        cleanup.callback(stop,proc)
        def cmd(**data):
            print(json.dumps(data),file=proc.stdin,flush=True)
            assert select.select([proc.stdout],[],[],20)[0], 'no reply'
            return json.loads(proc.stdout.readline())
        wait_until(lambda:cmd(js="!!document.querySelector('[data-proj]')") is True,'missing project',12)
        for kind in ['plain','repo','child','worktree','alias']:
            (home/'expected').write_text(str(folders[kind]))
            for source in ['pi','codex','cc101']:
                marker=home/('started-'+source)
                marker.unlink(missing_ok=True)
                params=dict(projectId=ids[kind],source=source,clientId=source+'-'+kind,text=TEXT,attachments=[])
                req=json.dumps(dict(method='session.create',params=params))
                result=cmd(js='window.webkit.messageHandlers.host.postMessage('+req+')')
                assert result.get('ok'),(kind,source,result.get('error',{}).get('code'))
                wait_until(marker.exists,'launch marker '+kind+' '+source,5)
                assert result['result']['session']['projectId']==ids[kind]
                print('created',kind,source,flush=True)
        assert cmd(quit=True)=={'ok':True}
        assert proc.wait(5)==0


if __name__=='__main__':
    if sys.argv[1]=='--window':
        window(Path(sys.argv[2]).resolve(),Path(sys.argv[3]).resolve())
    else:
        baseline(Path(sys.argv[1]).resolve(), '--old' in sys.argv)
