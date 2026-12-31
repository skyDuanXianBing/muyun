#!/usr/bin/env python3
"""Real desktop and isolated reader. Only transcript.* uses synthetic replies."""
import base64
import contextlib
import io
import json
import select
import socket
import socketserver
import subprocess as sp
import sys
import tempfile
import threading
import time
from pathlib import Path
from PIL import Image
from control import Fixture, DRIVER, front, stop, wait_until


class Server(socketserver.ThreadingUnixStreamServer):
    daemon_threads = True

    def __init__(self, runtime):
        self.runtime = runtime
        self.path = runtime.root/'synthetic.sock'
        self.model = 'one'
        self.queue = []
        self.actions = []
        self.failures = []
        self.submissions = 0
        self.attachment = False
        self.methods = ['controls', 'control', 'submit_v2', 'queue_remove', 'slash']
        super().__init__(str(self.path), Request)

    def controls(self):
        return dict(model=dict(current=self.model, settable=True, options=[
            dict(id='one', label='模型甲'), dict(id='two', label='模型乙')]),
            mode=dict(current='normal', settable=True, options=[
                dict(id='normal', label='询问'), dict(id='unsafe', label='不询问', risky=True)]),
            usage=dict(used=100, total=1000),
            can=dict(queue=True, steer=True, slash=True, attach=True, compact=True))

    def respond(self, method, p):
        if method == 'capabilities':
            return dict(type='transcript_capabilities', version=1, submit=True, resume_background=True,
                        controls_version=1, methods=['transcript.'+k for k in self.methods])
        assert method in self.methods
        assert p['pane_id'] == self.runtime.pane and p['terminal_id'] == self.runtime.term
        assert p['session_id'] and p['workspace_id']
        if method == 'controls':
            return dict(type='transcript_controls', controls=self.controls(), composer='empty', queue=self.queue)
        if method == 'slash':
            return dict(type='transcript_slash', items=[dict(id='short', name='/short', insert='/short ', kind='command')])
        assert p['client_id'] and p['expires_at_ms'] > time.time()*1000
        if method == 'control':
            self.actions.append(p['action'])
            if 'model' in p:
                self.model = p['model']
            if 'mode' in p:
                assert p['confirm'] is True
            return dict(type='transcript_control', status='applied', controls=self.controls())
        if method == 'queue_remove':
            assert p['queue_id'] == 'q'
            self.queue = []
            self.actions.append('removed')
            return dict(type='ok')
        assert method == 'submit_v2'
        self.submissions += 1
        if p.get('attachments'):
            f, = p['attachments']
            path = Path(f['path'])
            assert path.is_relative_to(self.runtime.root/'Library/Caches/local.muyun.desktop/attachments')
            assert path.stat().st_size == f['size'] and f['mime'] == 'image/png'
            self.attachment = True
        how = p['delivery']
        if self.submissions==1 and how=='now':
            return {'error':dict(code='agent_working')}
        if how == 'queue':
            assert not p.get('attachments')
            self.queue = [dict(id='q', client_id=p['client_id'], text=p['text'], delivery=how, removable=True)]
        elif not p.get('attachments'):
            if not p.get('clear_draft'):
                return {'error':dict(code='terminal_draft',clearable=True,draft_token='synthetic-token')}
            assert p['draft_token']=='synthetic-token'
            self.actions.append('cleared')
        return dict(type='transcript_submitted', status='queued' if self.queue else 'written', delivery=how)


class Request(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.settimeout(10)
        try:
            with self.request.makefile('rb') as stream:
                line = stream.readline(2**20)
                if not line:
                    return
                req = json.loads(line)
                if req['method'].startswith('transcript.'):
                    result = self.server.respond(req['method'].split('.')[1],req.get('params',{}))
                    response={'id':req['id']}
                    response.update(result if 'error' in result else dict(result=result))
                    self.request.sendall((json.dumps(response)+'\n').encode())
                    return
                # Forward only to this fixture's newly created named local service.
                with socket.socket(socket.AF_UNIX) as other:
                    other.connect(str(self.server.runtime.sock))
                    other.sendall(line)
                    while True:
                        ready, _, _ = select.select([self.request,other],[],[],10)
                        if not ready:
                            break
                        for src in ready:
                            data = src.recv(65536)
                            if not data:
                                return
                            (self.request if src is other else other).sendall(data)
        except (OSError, TimeoutError):
            return
        except Exception as exc:
            self.server.failures.append(type(exc).__name__)


def main(bundle,target,dest):
    dest.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='mv-',dir='/var/tmp') as tmp, contextlib.ExitStack() as cleanup:
        root=Path(tmp).resolve()
        r=Fixture(root,bundle,target,cleanup)
        (root/'driver').write_text(DRIVER)
        (r.project/'probe.md').write_text('fixture')
        r.start()
        r.populate(1)
        r.client()
        proxy=Server(r)
        cleanup.callback(proxy.server_close)
        threading.Thread(target=proxy.serve_forever,daemon=True).start()
        cleanup.callback(proxy.shutdown)
        original=front()
        child=sp.Popen([r.probe],env={**r.env,'MUYUN_PROBE_SOCKET':str(proxy.path)},stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.DEVNULL,text=True)
        cleanup.callback(stop,child)

        def call(**cmd):
            print(json.dumps(cmd),file=child.stdin,flush=True)
            assert select.select([child.stdout],[],[],10)[0], 'no reply'
            line=child.stdout.readline()
            assert line, ('no output',child.poll())
            return json.loads(line)

        def js(expression):
            return call(js=expression)

        def wait(expr):
            wait_until(lambda:js(expr) is True,'not ready: '+expr,8)

        def click(selector):
            node='document.querySelector('+json.dumps(selector)+')'
            wait('!!'+node)
            js(node+'.click()')

        def type_text(value):
            js("(()=>{const el=document.querySelector('#input');el.focus();el.value="+json.dumps(value)+";el.setSelectionRange(el.value.length,el.value.length);el.dispatchEvent(new Event('input',{bubbles:true}))})()")

        def shot(name):
            time.sleep(.25)
            path=dest/(name+'.png')
            assert call(shot=str(path))=={'ok':True}

        try:
            click('.agent')
            wait("!!document.querySelector('#input:enabled')")
            click('button[data-kind=model]')
            click('[data-do=ctl-set][data-id=two]')
            wait("document.querySelector('[data-kind=model]').textContent.includes('模型乙')")
            type_text('@probe')
            wait("!!document.querySelector('#completeList .opt')")
            shot('mention')
            type_text('/sho')
            wait("!!document.querySelector('#completeList .opt') && document.querySelector('#completeList').textContent.includes('short')")
            type_text('检查附件')
            img=io.BytesIO()
            Image.new('RGB',(32,32),(32,100,204)).save(img,format='PNG')
            png=base64.b64encode(img.getvalue()).decode()
            paste="""(()=>{const d=new DataTransfer();d.items.add(new File([Uint8Array.from(atob('%s'),s=>s.charCodeAt(0))],'截图.png',{type:'image/png'}));const e=new Event('paste',{bubbles:true,cancelable:true});Object.defineProperty(e,'clipboardData',{value:d});document.querySelector('#input').dispatchEvent(e)})()""" % png
            js(paste)
            wait("!!document.querySelector('.thumb:not(.loading)')")
            shot('attachment')
            click('[data-do=unfile]')
            wait("!document.querySelector('.thumb')")
            js(paste)
            wait("!!document.querySelector('.thumb:not(.loading)')")
            click('#send:enabled')
            wait_until(lambda:proxy.attachment,'attachment not submitted')
            # A busy refusal restores both fields. Queue only after removing the image.
            wait("!!document.querySelector('[data-do=unfile]')")
            click('[data-do=unfile]')
            wait("!document.querySelector('.thumb')")
            click('[data-do=deliver][data-id=queue]')
            if wait_until(lambda:proxy.queue,'queue missing'):
                wait("!!document.querySelector('[data-do=queue-undo]')")
                shot('queue')
                click('[data-do=queue-undo]')
                wait_until(lambda:'removed' in proxy.actions,'not removed')
                wait("document.querySelector('#input').value.includes('检查附件')")
            assert proxy.actions[0]=='set'
            if js("!!document.querySelector('.thumb')"):
                click('[data-do=unfile]')
            wait("!document.querySelector('.thumb')")
            type_text('检查再次确认')
            before=proxy.submissions
            click('#send:enabled')
            wait("!!document.querySelector('[data-do=clear-send]')")
            shot('draft')
            click('[data-do=clear-send]')
            wait("!!document.querySelector('dialog[open] button[value=yes]')")
            assert proxy.submissions==before+1 and 'cleared' not in proxy.actions
            click('dialog[open] button[value=yes]')
            wait_until(lambda:'cleared' in proxy.actions,'clear not confirmed')
            assert proxy.submissions==before+2
            assert front()==original and not proxy.failures
            assert call(quit=True)=={'ok':True}
            assert child.wait(5)==0
            print('Synthetic controls: model, @, slash, paste, discard, attachment; actions:',proxy.actions)
        except Exception:
            print('calls:',proxy.actions,'submissions:',proxy.submissions,'failures:',proxy.failures)
            if child.poll() is None:
                shot('failed-'+str(time.time_ns()))
            raise


if __name__=='__main__':
    main(*(Path(s).resolve() for s in sys.argv[1:]))
