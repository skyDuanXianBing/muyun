#!/usr/bin/env python3
"""Real WK and isolated Pi transcript; reports only aggregate timings and counts."""
import base64
import contextlib
import io
import json
from pathlib import Path
import select
import subprocess as sp
import sys
import tempfile
import time
from PIL import Image
from control import Fixture, stop, wait_until


def main(bundle, target):
    with tempfile.TemporaryDirectory(prefix='orig-', dir='/var/tmp') as tmp, contextlib.ExitStack() as cleanup:
        root = Path(tmp).resolve()
        r = Fixture(root, bundle, target, cleanup)
        png = io.BytesIO()
        Image.new('RGB', (640, 320), '#418ae0').save(png, format='PNG')
        photo = dict(type='image', mimeType='image/png', data=base64.b64encode(png.getvalue()).decode())
        full = '长' * 49000 + ' end!'
        with r.record.open('a') as f:
            parent = 'one'
            def message(key, role, content, **extra):
                nonlocal parent
                print(json.dumps(dict(type='message', id=key, parentId=parent,
                                      message=dict(role=role, content=content, **extra))), file=f)
                parent = key
            for i in range(30):
                message(str(i), 'user', [photo, dict(type='text', text=f'fixture {i}')])
            message('a', 'assistant', [dict(type='toolCall', id='call', name='read', arguments={'path':'fixture'})])
            message('b', 'toolResult', [dict(type='text', text=full), photo], toolCallId='call')
        r.start()
        r.populate(1)
        r.client()
        wid = r.snapshot()['workspaces'][0]['workspace_id']
        child = sp.Popen([r.probe], env={**r.env, 'MUYUN_PROBE_SOCKET':str(r.sock)}, stdin=sp.PIPE,
                         stdout=sp.PIPE, stderr=sp.DEVNULL, text=True)
        cleanup.callback(stop,child)
        def cmd(**job):
            print(json.dumps(job),file=child.stdin,flush=True)
            assert select.select([child.stdout],[],[],18)[0],('no response',child.poll())
            return json.loads(child.stdout.readline())
        def js(expr, w=None):
            return cmd(js=expr,**({'window':w} if w else {}))
        def call(w,method,params,fail=None):
            reply=js('window.webkit.messageHandlers.host.postMessage('+json.dumps(dict(method=method,params=params))+')',w)
            if fail:
                assert not reply.get('ok') and reply['error']['code'] in fail,(method,reply.get('error'))
                return
            assert reply.get('ok'),(method,reply.get('error'))
            return reply['result']
        wait_until(lambda:js("!!document.querySelector('#main .orig')") is True,'missing image block',15)
        w=cmd(windows=True)[0]['id']
        wait_until(lambda:js("!!document.querySelector('#main .orig canvas')") is True,'missing thumbnail',8)
        assert js("!document.querySelector('.call-pics canvas')") is True
        assert js("(()=>{const t=document.querySelector('.tools'),c=t.querySelector('.call'); t.open=c.open=true;c.querySelector('.call-pics').scrollIntoView();return true})()") is True
        wait_until(lambda:js("!!document.querySelector('.call-pics canvas')") is True,'tool thumbnail',8)
        js("document.querySelector('[data-do=output][data-id=more]').click()")
        wait_until(lambda:js("!!document.querySelector('[data-do=output][data-id=all]')") is True,'missing partial state')
        js("document.querySelector('[data-do=output][data-id=all]').click()")
        wait_until(lambda:js("document.querySelector('.out-bar').textContent.includes('已读完')") is True,'full output',8)
        assert js("new TextEncoder().encode(document.querySelector('.call .out').textContent).length")==len(full.encode())
        print('automatic and expanded tool thumbnails, UTF-8 partial + complete passed',flush=True)
        js("document.querySelector('.tools').open=false")
        time.sleep(.35)
        timing=js('''(async()=>{
            const el=[...document.querySelectorAll('#main *')].find(e=>e.scrollHeight>e.clientHeight+500&&/auto|scroll/.test(getComputedStyle(e).overflowY));
            const a=[],seen=new Set(),start=performance.now();let last=0;
            await new Promise(done=>requestAnimationFrame(function frame(t){
              const elapsed=t-start;if(last&&elapsed>350)a.push(t-last);last=t;
              const n=(elapsed%3200)/3200;
              el.scrollTop=(el.scrollHeight-el.clientHeight)*(1-Math.min(1,n*1.26));
              document.querySelectorAll('.orig canvas').forEach(c=>seen.add(c));
              if(elapsed<6300) requestAnimationFrame(frame);else done();
            }));a.sort((x,y)=>x-y);return {frames:a.length,p50:a[Math.floor(a.length*.50)],p95:a[Math.floor(a.length*.95)],canvases:seen.size};
        })()''')
        assert timing.get('frames',0)>100,timing
        print('real WK scroll',timing,flush=True)
        sid=call(w,'history.list',dict(projectId=wid,limit=5))['items'][0]['id']
        call(w,'session.window',dict(sessionId=sid))
        other=next(v['id'] for v in cmd(windows=True) if v['id']!=w)
        wait_until(lambda:js("!!document.querySelector('#main .orig canvas')",other) is True,'second window thumbnail',14)
        def request(win):
            data=call(win,'session.open',dict(sessionId=sid,limit=6))
            row=next(m for m in data['messages'] if m['role']=='user')
            b=next(v for v in row['blocks'] if v['type']=='image')
            return dict(sessionId=sid,binding=data['binding'],messageId=row['id'],blockId=b['id'],imageRef=b['imageRef'])
        a,b=request(w),request(other)
        call(other,'message.image',dict(b,imageRef=a['imageRef']),['denied'])
        call(w,'message.image',dict(a,imageRef='f'*32),['denied'])
        call(w,'message.image',dict(a,path='/not-a-file'),['denied'])
        image=call(w,'message.image',a)
        assert image['size']==len(png.getvalue()) and image['mime']=='image/png'
        def load(win,url):
            return js('new Promise(done=>{let i=new Image;i.onload=()=>done(i.width);i.onerror=()=>done(false);i.src='+json.dumps(url)+'})',win)
        assert load(other,image['url']) is False
        assert load(w,image['url'])==640
        second=call(w,'message.image',a)
        call(w,'session.close',dict(sessionId=sid))
        assert load(w,second['url']) is False
        twin=r.record.with_suffix('.replacement')
        twin.write_bytes(r.record.read_bytes())
        twin.replace(r.record)
        call(other,'message.image',b,['history_stale','binding_stale'])
        print('cross-window reference and URL, forgery, path, close, replacement denied',flush=True)
        assert cmd(quit=True)=={'ok':True}
        assert child.wait(5)==0
        assert timing['p95']<=12,timing


if __name__=='__main__':
    main(*(Path(s).resolve() for s in sys.argv[1:]))
