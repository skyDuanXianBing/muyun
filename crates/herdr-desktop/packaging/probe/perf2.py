#!/usr/bin/env python3
"""120 Hz WK/AppKit probe, using a disposable local runtime and synthetic output.
No global input, account access or screen capture. No transcript text in reports.
Run with the staging bundle and release directory, optionally selected scenarios.
"""
import contextlib
import json
import math
import os
from pathlib import Path
import select
import subprocess as sp
import sys
import tempfile
import time
from control import Fixture, stop, wait_until

# Three reproducible rendering workloads, not calls to online models. The real
# server, PTY, viewport decoder, VT and native window are on the measured path.
DRIVER = r'''#!/usr/bin/python3
import os,tty,select,time
from pathlib import Path
root=Path(os.environ['HOME']); tty.setraw(0)
size=root/('size-'+str(os.getpgrp())); last=None; old=None; count=echo=0
next_frame=time.monotonic()
while True:
    cols,rows=os.get_terminal_size(0)
    if (cols,rows)!=last:
        last=(cols,rows);size.write_text('%d %d'%last)
    mode=(root/'mode').read_text().strip()
    if mode!=old:
        old=mode;count=echo=0;os.write(1,b'\x1b[2J\x1b[H\x1b[?25l');next_frame=time.monotonic()
    now=time.monotonic()
    if now>=next_frame and mode in ('pi','codex','cc101'):
        count+=1; next_frame=max(next_frame+1/120,now+.001)
        if mode=='pi':
            body=''.join('\x1b[32m%06d\x1b[0m 读取 进度 %s\r\n'%(count,'abc '*12) for _ in range(3))
        elif mode=='codex':
            body=''.join('\x1b[%d;1H\x1b[36m%06d\x1b[0m %s'%(i,count,'delta '*9) for i in [1,rows//2,rows-1])
        else:
            body='\x1b[H'+''.join('\x1b[%d;1H\x1b[33m%06d\x1b[0m %s'%(i,count if i==rows-1 else i,'查询 中文 · '*5) for i in range(1,rows))
        os.write(1,body.encode())
    timeout=max(0.,min(.004,next_frame-time.monotonic())) if mode in ('pi','codex','cc101') else .01
    if select.select([0],[],[],timeout)[0]:
        keys=os.read(0,1024)
        if not keys:break
        for _ in range(keys.count(b'x')):
            if mode=='hidden':time.sleep(.45)
            echo+=1;os.write(1,('\x1b[HPF-ECHO:%03d'%echo).encode())
'''


def load():
    # Skip the cumulative row. Unlike top, iostat does not enumerate and
    # inspect every task while we try to establish an unloaded baseline.
    raw=sp.check_output(['/usr/sbin/iostat','-c','3','-w','1'],text=True)
    samples=[float(row.split()[-4]) for row in raw.splitlines()[-2:]]
    idle=sum(samples)/len(samples)
    processes=sp.check_output(['/bin/ps','-A','-o','pcpu=,comm='],text=True)
    builders=['rustc','swift-frontend','clang','ld','zig','cargo','xcodebuild','clippy-driver']
    builds=[Path(cmd).name for line in processes.splitlines() if len(line.split(None,1))==2
            for cpu,cmd in [line.split(None,1)] if float(cpu)>5 and Path(cmd).name in builders]
    return dict(idle=idle,samples=samples,load1=round(os.getloadavg()[0],2),builders=builds)


def history(r):
    other=r.record.with_name('long.jsonl')
    # A valid, sparse-in-content 145 MiB JSONL, not a dump of a user session.
    with other.open('w') as out:
        print(json.dumps(dict(type='session',version=3,cwd=str(r.project),id='perf-long')),file=out)
        pad='x'*21200
        for i in range(7100):
            txt=f'fixture {i} '+('问答与滚动 '*10 if i%2==0 else '```rust\nfn probe() { let x = 3; }\n```\n'+('output '*12))
            item=dict(type='message',id=str(i),parentId=str(i-1) if i else None,unused=pad,
                      message=dict(role='assistant' if i%2 else 'user',content=txt))
            print(json.dumps(item,separators=(',',':')),file=out)


class Measure:
    def __init__(self,r,cleanup):
        self.r=r
        self.child=sp.Popen([r.probe],env={**r.env,'MUYUN_PROBE_SOCKET':str(r.sock)},
                            stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.DEVNULL,text=True)
        cleanup.callback(stop,self.child)
        alias=Path(self.cmd(testConfig=True)['path'])
        assert alias.parent==Path('/private/tmp') and (alias/'herdr/herdr.sock').resolve()==r.sock
        (alias/'herdr/herdr-client.sock').symlink_to(r.sock.with_name('herdr-client.sock'))
        self.perf('size',w=1480,h=800)
        self.wait("!!document.querySelector('#main .msg')")
        script=Path(__file__).with_name('perf2.js').read_text()
        assert self.js(script) is True
        self.js("document.querySelector('#tree [data-do=proj][aria-expanded=false]')?.click()")
        self.wait("new Set([...document.querySelectorAll('#side [data-do=open]')].map(e=>e.dataset.id)).size>=2")
        time.sleep(.4)

    def cmd(self,**job):
        print(json.dumps(job),file=self.child.stdin,flush=True)
        assert select.select([self.child.stdout],[],[],25)[0],('window timeout',self.child.poll())
        line=self.child.stdout.readline()
        assert line,('window exited',self.child.poll())
        answer=json.loads(line)
        if isinstance(answer,dict) and answer.get('error'):raise AssertionError(answer['error'])
        return answer

    def js(self,expr):return self.cmd(js=expr)
    def perf(self,op,**p):return self.cmd(perf=dict(op=op,**p))
    def wait(self,expr):wait_until(lambda:self.js(expr) is True,'condition failed: '+expr,12)
    def mode(self,name):
        tmp=self.r.root/'next-mode';tmp.write_text(name);tmp.replace(self.r.root/'mode')
        time.sleep(.42)
    def view(self,name):
        self.js(f"document.querySelector('#bar [data-do=view][data-id={name}]').click()")
        self.wait("!!document.querySelector('#term.native')" if name=='term' else "!!document.querySelector('#main .msg')")
        time.sleep(.35)
    def hidden(self):
        def visible(on):
            self.js("import('./js/bridge/index.js').then(b=>b.call('terminal.update',{visible:"+json.dumps(on)+"})).then(()=>true)")
        self.mode('hidden')
        assert self.perf('start') and self.perf('key')
        visible(False)
        time.sleep(.8)
        assert not self.perf('ready'),'echo painted while covered'
        visible(True)
        wait_until(lambda:self.perf('ready'),'lost final echo on uncover',2)
        n=self.perf('finish')
        assert n['echo_to_paint_end']['n']==1 and n['dirty_rows']>0
        print('covered: delayed final echo seen on uncover',flush=True)

    def settle(self,side):
        point=self.js(f"perfProbe.grip('{side}')")
        start=self.r.size()
        assert self.perf('start') and self.perf('down',**point,t=time.monotonic())
        self.wait("document.querySelector('#win').classList.contains('dragging')")
        for step in range(1,6):
            self.perf('move',x=point['x']+step*10,y=point['y'],t=time.monotonic())
            time.sleep(.07)
        assert self.r.size()==start,'PTY reflowed during drag'
        self.perf('up',x=point['x']+50,y=point['y'],t=time.monotonic())
        wait_until(lambda:self.r.size()!=start,'no final resize',3)
        time.sleep(.2)
        n=self.perf('finish')
        assert n['spans']['grid.resize']['count']==1
        assert (self.r.size()[0]-start[0])*(1 if side=='right' else -1)>0
        print(side,'single final resize',start,self.r.size(),flush=True)

    def panel(self,on):
        if self.js("!document.querySelector('#panel').hidden")!=on:
            self.js("document.querySelector('#panelToggle').click()")
            time.sleep(.4)
    def sweep(self,side=None):
        point=self.js(f"perfProbe.grip('{side}')") if side else None
        if side:
            assert point, 'missing handle: '+side
            assert self.perf('down',**point,t=time.monotonic()),'native hit test outside WK'
            time.sleep(.08)
            assert self.js("document.querySelector('#win').classList.contains('dragging')"),'WK did not capture pointer'
        t0=time.monotonic();sent=0
        while True:
            now=time.monotonic();dt=now-t0
            if dt>=4:break
            # Constant 120 pt/s to distinguish real missed width updates from
            # duplicate integer positions near the turning points of a sine.
            f=1-abs(dt%2-1) if side else (1-math.cos(math.pi*dt))/2
            if side:
                self.perf('move',x=point['x']+round(120*f),y=point['y'],t=now)
            else:self.perf('size',w=1480-round(260*f),h=800-round(100*f))
            sent+=1
            time.sleep(max(0,(math.floor((time.monotonic()-t0)*120)+1)/120-(time.monotonic()-t0)))
        if side:self.perf('up',**point,t=time.monotonic())
        else:self.perf('size',w=1480,h=800)
        time.sleep(.15)
        return sent
    def run(self,name):
        assert self.perf('start')
        if name=='scroll':
            web=self.js('perfProbe.scroll()')
        elif name=='toggle':
            web=self.js('perfProbe.toggle()')
        else:
            self.js(f"perfProbe.start('{name}')")
            if name=='enter-long':
                self.js('perfProbe.switchTo(1)')
            elif name=='switch':
                for i in [1,0]*4:self.js(f'perfProbe.switchTo({i})')
            elif name.endswith('drag'):
                self.sweep('left' if name.startswith('left') else 'right')
            elif name=='resize':self.sweep()
            elif name in ('echo','key'):
                for i in range(30):
                    assert self.perf(name)
                    wait_until(lambda:self.perf('ready'),'missing echo',1.5)
            else:time.sleep(4)
            web=self.js('perfProbe.finish()')
        native=self.perf('finish')
        print(json.dumps(dict(case=name,web=web,native=native)),flush=True)
        if name.endswith('drag'):
            assert web['moveIntervals']['n']>100,'drag events did not reach WK'
            assert not self.js("document.querySelector('#win').classList.contains('dragging')"),'capture did not end'
        if name in ('pi','codex','cc101'):assert native['paints']>25,'no terminal activity'
        if name in ('echo','key'):assert native['echo_to_paint_end']['n']==30


def main(bundle,target,cases):
    before=load();print(json.dumps(dict(before=before)),flush=True)
    # Ten logical CPUs on the test host: require seven free and no builds.
    if before['idle']<70 or before['builders']:raise SystemExit('busy, skip benchmark')
    pick=lambda k:not cases or k in cases
    with tempfile.TemporaryDirectory(prefix='pf2-',dir='/var/tmp') as tmp,contextlib.ExitStack() as cleanup:
        r=Fixture(Path(tmp).resolve(),bundle,target,cleanup)
        (r.root/'mode').write_text('quiet');(r.root/'driver').write_text(DRIVER)
        history(r);r.start();r.populate(1);r.client();m=Measure(r,cleanup)
        if 'enter-long' in cases:
            m.run('enter-long')
            m.js('perfProbe.start("exit-long")');m.js('perfProbe.switchTo(0)');m.js('perfProbe.finish()')
        if pick('switch'):m.run('switch')
        if pick('scroll'):
            m.js('perfProbe.start("enter-long")');m.js('perfProbe.switchTo(1)');m.js('perfProbe.finish()')
            time.sleep(.35);m.run('scroll');m.js('perfProbe.start("exit-long")');m.js('perfProbe.switchTo(0)');m.js('perfProbe.finish()')
        if pick('toggle'):m.run('toggle')
        if pick('chat-drag'):m.panel(True);m.run('chat-drag');m.panel(False)
        if not cases or cases-{'enter-long','switch','scroll','toggle','chat-drag'}:
            m.view('term')
            for name in ('quiet','echo','key','pi','codex','cc101'):
                if pick(name):m.mode(name);m.run(name)
            if pick('hidden'):m.hidden()
            m.mode('quiet')
            if pick('right-drag'):m.panel(True);m.run('right-drag');m.panel(False)
            if 'left-drag' in cases:m.run('left-drag')
            if pick('resize'):m.run('resize')
            if 'settle' in cases:
                m.settle('left');m.panel(True);m.settle('right')
        m.cmd(quit=True);assert m.child.wait(5)==0
    print(json.dumps(dict(after=load())),flush=True)


if __name__=='__main__':main(Path(sys.argv[1]).resolve(),Path(sys.argv[2]).resolve(),set(sys.argv[3:]))
