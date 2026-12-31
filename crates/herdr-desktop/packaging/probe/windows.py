#!/usr/bin/env python3
"""Exercise multiple native windows with isolated readers and a synthetic PTY."""
import contextlib
import json
from pathlib import Path
import select
import subprocess as sp
import sys
import tempfile
import time
from control import DRIVER, Fixture, stop, wait_until


def main(bundle, target):
    with tempfile.TemporaryDirectory(prefix='mw-',dir='/var/tmp') as tmp,contextlib.ExitStack() as cleanup:
        r=Fixture(Path(tmp).resolve(),bundle,target,cleanup)
        (r.root/'driver').write_text(DRIVER.replace("parentId='guess' if file.stem=='test' else 'one'","parentId='one'"))
        sp.run(['git','init','-q',str(r.project)],env=r.env,check=True)
        r.start()
        r.populate(1)
        r.client()
        wid=r.snapshot()['workspaces'][0]['workspace_id']
        def launch():
            child=sp.Popen([r.probe],env={**r.env,'MUYUN_PROBE_SOCKET':str(r.sock)},stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.DEVNULL,text=True)
            cleanup.callback(stop,child)
            return child
        child=launch()
        def cmd(**job):
            print(json.dumps(job),file=child.stdin,flush=True)
            assert select.select([child.stdout],[],[],15)[0],('no response',child.poll())
            line=child.stdout.readline()
            assert line,('closed',child.poll())
            return json.loads(line)
        def call(window,method,expect=None,**p):
            result=cmd(window=window,js='window.webkit.messageHandlers.host.postMessage('+json.dumps(dict(method=method,params=p))+')')
            assert result.get('ok')==(expect is None),(method,result.get('error'),expect)
            if expect:
                assert result['error']['code']==expect,(method,result['error'])
                return
            return result['result']
        def windows():
            return {row['id']:row for row in cmd(windows=True)}
        def geometry(row):
            return tuple(row[k] for k in ('x','y','width','height'))
        def ready(w,solo):
            wait_until(lambda:cmd(window=w,js="!!document.querySelector('#input') && document.querySelector('#win').classList.contains('solo')") is solo and cmd(window=w,js="!!document.querySelector('#input')") is True,'missing composer/solo',14)
        def open_second(main):
            call(main,'session.window',sessionId=sid)
            ids=windows().keys()-{main}
            assert len(ids)==1,ids
            other=ids.pop()
            ready(other,True)
            return other
        primary=next(iter(windows()))
        alias=Path(cmd(testConfig=True)['path'])
        assert alias.parent==Path('/private/tmp') and (alias/'herdr/herdr.sock').resolve()==r.sock
        (alias/'herdr/herdr-client.sock').symlink_to(r.sock.with_name('herdr-client.sock'))
        ready(primary,False)
        sid=call(primary,'history.list',projectId=wid,limit=5)['items'][0]['id']
        call(primary,'session.window',sessionId='missing',expect='not_found')
        other=open_second(primary)
        call(primary,'session.window',sessionId=sid)
        assert set(windows())=={primary,other}
        call(other,'window.pin',on=1,expect='denied')
        assert call(other,'window.pin',on=True)['pinned']
        assert windows()[other]['level']>windows()[primary]['level']
        assert not call(other,'window.pin',on=False)['pinned']
        for w in [primary,other]:
            assert cmd(window=w,js="(async()=>{const b=await import('app-ui://ui/js/bridge/index.js');window.changes=[];for(const k of ['prefs.changed','session.patch','file.changed','changes.changed'])b.on(k,s=>changes.push([k,s]));return true})()") is True
        call(primary,'prefs.set',patch={'probeTest':'shared'})
        wait_until(lambda:cmd(window=other,js="changes.some(([k,v])=>k==='prefs.changed'&&v.patch.probeTest==='shared')") is True,'missing preferences')
        assert not cmd(window=primary,js="changes.some(([k,v])=>k==='prefs.changed'&&v.patch.probeTest==='shared')")
        print('two live windows, reuse, isolated pin and prefs fanout passed',flush=True)
        left,right=(r.project/'main.txt',r.project/'solo.txt')
        for w,path in [(primary,left),(other,right)]:
            call(w,'files.watch',paths=[str(path)])
            call(w,'changes.watch',projectId=wid)
        call(other,'changes.watch',projectId=None)
        call(primary,'changes.list',projectId=wid)
        left.write_text('first')
        right.write_text('second')
        def events(w,name):
            return cmd(window=w,js=f"changes.filter(([k])=>k==='{name}').map(([,v])=>v)")
        for w,path in [(primary,left),(other,right)]:
            wait_until(lambda:events(w,'file.changed'),'missing file signal')
            assert {v['path'] for v in events(w,'file.changed')}=={str(path)}
        wait_until(lambda:events(primary,'changes.changed'),'missing git signal',9)
        assert not events(other,'changes.changed')
        call(primary,'changes.watch',projectId=None)
        print('per-window file and git watches passed',flush=True)
        submit=dict(sessionId=sid,clientId='window-test-1',text='检查下一步',attachments=[])
        tickets={w:call(w,'session.open',sessionId=sid,limit=20)['binding'] for w in [primary,other]}
        call(primary,'session.send',binding=tickets[primary],**submit)
        call(other,'session.send',expect='duplicate_request',binding=tickets[other],**submit)
        wait_until(lambda:(r.root/'enter-test').exists(),'missing Enter')
        for kind in ['paste','enter']:
            assert (r.root/(kind+'-test')).read_text()=='1'
        print('same clientId in two windows: one paste, one Enter',flush=True)
        def append(marker,parent):
            with r.record.open('a') as f:
                print(json.dumps(dict(type='message',id=marker,parentId=parent,message=dict(role='assistant',content=[dict(type='text',text=marker)]))),file=f)
        def saw(w,marker):
            wait_until(lambda:cmd(window=w,js=f"changes.some(([k,v])=>k==='session.patch'&&JSON.stringify(v).includes('{marker}'))") is True,marker,12)
        append('doubleprobe','sent')
        saw(primary,'doubleprobe')
        saw(other,'doubleprobe')
        rect=dict(x=270,y=90,width=400,height=250)
        call(other,'terminal.attach',sessionId=sid,rect=rect)
        call(primary,'terminal.attach',sessionId=sid,rect=rect,expect='conflict')
        call(other,'terminal.detach')
        call(primary,'terminal.attach',sessionId=sid,rect=rect)
        call(primary,'terminal.detach')
        print('independent subscriptions, terminal conflict and hand-back passed',flush=True)
        assert cmd(window=other,moveWindow=True)
        saved=windows()[other]
        assert cmd(window=other,closeWindow=True)
        wait_until(lambda:set(windows())=={primary},'session did not close')
        append('primaryprobe','doubleprobe')
        saw(primary,'primaryprobe')
        other=open_second(primary)
        restored=windows()[other]
        assert geometry(saved)==geometry(restored),(saved,restored)
        assert cmd(window=primary,closeWindow=True)
        wait_until(lambda:set(windows())=={other},'primary did not close')
        assert cmd(window=other,js="(async()=>{const b=await import('app-ui://ui/js/bridge/index.js');window.changes=[];b.on('session.patch',s=>changes.push(['session.patch',s]));return true})()") is True
        append('soloprobe','primaryprobe')
        saw(other,'soloprobe')
        assert cmd(quit=True)=={'ok':True}
        assert child.wait(5)==0
        child=launch()
        primary=next(iter(windows()))
        ready(primary,False)
        call(primary,'history.list',projectId=wid,limit=5)
        other=open_second(primary)
        restored=windows()[other]
        assert geometry(saved)==geometry(restored),(saved,restored)
        assert cmd(quit=True)=={'ok':True}
        assert child.wait(5)==0
        print('close either side without losing pushes; reopen and relaunch frame passed')


if __name__=='__main__':
    main(*(Path(s).resolve() for s in sys.argv[1:]))
