#!/usr/bin/env python3
"""Real isolated WebKit views, mock sites on loopback, no external requests."""
import contextlib
import http.server
import json
import select
import subprocess as sp
import sys
import tempfile
import threading
from pathlib import Path
from control import Fixture, stop, wait_until


class Site(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path == '/remote-redirect':
            self.send_response(302)
            self.send_header('Location', 'http://127.0.0.2:1/not-allowed')
            self.end_headers()
            return
        if self.path == '/redirect':
            self.send_response(302)
            self.send_header('Location', 'app-ui://ui/index.html')
            self.end_headers()
            return
        self.send_response(200)
        self.send_header('Content-Type','text/html')
        if self.path == '/download':
            self.send_header('Content-Disposition','attachment; filename=test.html')
        self.end_headers()
        body = '''<title>test</title><script>
          document.title = window.webkit?.messageHandlers?.host ? 'bridge-leak' :
                           (document.cookie ? 'cookie' : 'isolated');
          document.cookie = 'private=1';
          if(location.pathname === '/popup') document.title=window.open('app-ui://ui/index.html')?'popup-leaked':'popup-blocked';
        </script>'''
        if self.path == '/frame':
            body += '<iframe src="app-file://preview/00000000000000000000000000000000"></iframe>'
        self.wfile.write(body.encode())


def main(bundle,target):
    with tempfile.TemporaryDirectory(prefix='mp-',dir='/var/tmp') as tmp,contextlib.ExitStack() as cleanup:
        r=Fixture(Path(tmp).resolve(),bundle,target,cleanup)
        r.start()
        r.populate(1)
        server=http.server.ThreadingHTTPServer(('127.0.0.1',0), Site)
        threading.Thread(target=server.serve_forever,daemon=True).start()
        cleanup.callback(server.server_close)
        cleanup.callback(server.shutdown)
        base=f'http://127.0.0.1:{server.server_port}'
        child=sp.Popen([r.probe],env={**r.env,'MUYUN_PROBE_SOCKET':str(r.sock)},stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.DEVNULL,text=True)
        cleanup.callback(stop,child)

        def js(expr):
            print(json.dumps({'js':expr}),file=child.stdin,flush=True)
            assert select.select([child.stdout],[],[],12)[0], 'no reply'
            return json.loads(child.stdout.readline())

        def call(method,expect=None,**params):
            result=js('window.webkit.messageHandlers.host.postMessage('+json.dumps(dict(method=method,params=params))+')')
            assert result.get('ok')==(expect is None), (method,result)
            if expect:
                assert result['error']['code']==expect

        def check(condition):
            try:
                wait_until(lambda:js('window.states.some(s=>'+condition+')') is True,condition,6)
            except AssertionError:
                print(js('window.states.slice(-6)'))
                raise
            js('window.states.length=0')

        wait_until(lambda:js("!!document.querySelector('.agent')") is True,'agent missing',12)
        assert js("(async()=>{const b=await import('app-ui://ui/js/bridge/index.js');window.states=[];b.on('web.state',s=>window.states.push(s));return true})()") is True
        rect=dict(x=300,y=100,width=300,height=200)
        for url in ['file:///tmp','http://localhost.invalid/','http://x@localhost/','app-ui://ui/index.html']:
            call('web.open',url=url,rect=rect,expect='url_not_allowed')
        call('web.open',url=base+'/',rect=rect)
        check("!s.loading && s.title==='isolated'")
        call('web.update',visible=False)
        call('web.update',visible=True,rect=rect)
        call('web.open',url=base+'/second',rect=rect)
        check("!s.loading && s.canBack && s.title==='cookie'")
        call('web.go',action='back')
        check('!s.loading && s.canForward')
        call('web.open',url=base+'/popup',rect=rect)
        check("!s.loading && (s.title==='popup-blocked'||s.error==='blocked')")
        for path in ['/frame','/redirect','/download','/remote-redirect']:
            call('web.open',url=base+path,rect=rect)
            check("s.error==='blocked'")
        call('web.close')
        call('web.open',url=base+'/',rect=rect)
        check("!s.loading && s.title==='isolated'")
        call('web.close')
        server.shutdown()
        server.server_close()
        call('web.open',url=base+'/off',rect=rect)
        check("s.error==='refused'")
        call('web.close')
        print('real WK loopback, no bridge, history, iframe, popup, redirect, download, ephemeral cookies, refusal passed')
        print('{"quit":true}',file=child.stdin,flush=True)
        assert child.wait(5)==0


if __name__=='__main__':
    main(*(Path(s).resolve() for s in sys.argv[1:]))
