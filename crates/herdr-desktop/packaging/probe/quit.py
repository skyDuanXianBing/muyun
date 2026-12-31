#!/usr/bin/env python3
"""Exit paths, drafts and service continuity in a private session. No global input."""
from pathlib import Path
import sys,tempfile,contextlib,time,select,json,subprocess as sp,threading
from runtime import Runtime,wait_until,stop
from controls import Server

def run(r,mode,proxy):
    probe=r.probe
    child=sp.Popen([probe],env={**r.env,'MUYUN_PROBE_SOCKET':str(proxy.path if mode=='queued' else r.sock)},stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.DEVNULL,text=True)
    def cmd(**req):
        print(json.dumps(req),file=child.stdin,flush=True)
        assert select.select([child.stdout],[],[],8)[0]
        return json.loads(child.stdout.readline())
    try:
        wait_until(lambda:cmd(js="!!document.querySelector('.agent')") is True,'missing session',10)
        cmd(js="document.querySelector('.agent').click()")
        wait_until(lambda:cmd(js="!!document.querySelector('#input:enabled')") is True,'missing input',9)
        marker='test-'+mode
        if mode=='queued':
            wait_until(lambda:cmd(js="!!document.querySelector('.queue-row')") is True,'no pending row')
        if mode=='multi':
            primary=cmd(windows=True)[0]['id']
            wid=r.snapshot()['workspaces'][0]['workspace_id']
            def call(fn,p):return cmd(window=primary,js='window.webkit.messageHandlers.host.postMessage('+json.dumps(dict(method=fn,params=p))+')')
            sid=call('history.list',dict(projectId=wid,limit=5))['result']['items'][0]['id']
            assert call('session.window',dict(sessionId=sid))['ok']
            wait_until(lambda:len(cmd(windows=True))==2,'no solo window')
            time.sleep(.5)
        assert cmd(js="(()=>{let e=document.querySelector('#input');e.value='"+marker+"';e.dispatchEvent(new Event('input',{bubbles:true}));return true})()") is True
        if mode=='timeout':
            time.sleep(1.25)
            # Keep the flush promise pending even though the previous save
            # completed, forcing the host's timeout rather than a normal ack.
            assert cmd(js="(()=>{Promise.all=()=>new Promise(()=>{});return true})()") is True
        start=time.monotonic()
        if mode=='close':
            assert cmd(closeWindow=True) is True
        elif mode in ('menu','key','twice'):
            assert cmd(quitRoute=mode) is True
        else:assert cmd(quit=True)=={'ok':True}
        code=child.wait(3)
        elapsed=time.monotonic()-start
        assert code==0 and elapsed<(3 if mode=='timeout' else 2),(mode,code,elapsed)
        if mode=='timeout':assert elapsed>=.48,elapsed
        drafts=list(r.root.glob('Library/Application Support/*/drafts.json'))
        assert len(drafts)==1 and marker in drafts[0].read_text(),(mode,'draft missing')
        assert r.current_pid()==r.pid and r.snapshot()['agents']
        print(mode,round(elapsed,3),'draft persisted, agent still alive',flush=True)
    finally:
        if child.poll() is None:stop(child)

def main(bundle,target):
    with tempfile.TemporaryDirectory(prefix='mq-',dir='/var/tmp') as d,contextlib.ExitStack() as cleanup:
        r=Runtime(Path(d).resolve(),bundle,target,cleanup)
        r.env['HERDR_ENV']='1'
        r.start()
        r.populate(1)
        r.client()
        proxy=Server(r)
        cleanup.callback(proxy.server_close)
        threading.Thread(target=proxy.serve_forever,daemon=True).start()
        cleanup.callback(proxy.shutdown)
        proxy.queue=[dict(id='q',client_id='c1',text='pending',delivery='queue',removable=True)]
        for mode in sys.argv[3:] or ['quit','close','multi','menu','key','twice','timeout','queued']:
            run(r,mode,proxy)
            assert len(proxy.queue)==1 and not proxy.actions and not proxy.failures

if __name__=='__main__':
    main(Path(sys.argv[1]).resolve(),Path(sys.argv[2]).resolve())
