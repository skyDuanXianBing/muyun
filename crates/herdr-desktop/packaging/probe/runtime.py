#!/usr/bin/env python3
"""macOS test harness: real, private release runtime in a brand new HOME.
No user sockets, real agents, profile scripts or environment inheritance. Only
the test binary copied from the supplied release bundle is ever started.
"""
import contextlib
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import shutil
import socket
import struct
import subprocess as sp
import sys
import tempfile
import termios
import threading
import time

SHELL = """#!/usr/bin/python3
import os,select,sys,time,tty
from pathlib import Path
root = Path(os.environ['HOME'])
tty.setraw(0)
pid = str(os.getpgrp())
while True:
    w,h = os.get_terminal_size(0)
    (root / ('size-'+pid)).write_text(f'{w} {h}')
    if (root/'sample').exists():
        if globals().get('size')!=(w,h):
            size=w,h
            os.write(1,b'\\x1b[2J\\x1b[H'+(root/'sample').read_bytes())
    else:
        os.write(1, ('\\x1b[32m%09d 你好\\x1b[0m\\r\\n' % (time.monotonic_ns()%1000000000)).encode())
    ready,_,_ = select.select([0],[],[],.04)
    if ready:
        data=os.read(0,4096)
        if not data: break
        if b'x' in data:
            with (root / 'echo').open('a') as f:
                for _ in range(data.count(b'x')): f.write(str(time.time_ns())+'\\n')
"""

def wait_until(check, description, seconds=5):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        try:
            value = check()
            if value:
                return value
        except (ConnectionError, FileNotFoundError, ValueError):
            pass
        time.sleep(.04)
    raise AssertionError(description)


def drain(fd):
    try:
        while os.read(fd, 65536):
            pass
    except OSError:
        pass


def stop(child):
    if child.poll() is not None:
        return
    child.terminate()
    try:
        child.wait(2)
    except sp.TimeoutExpired:
        child.kill()
        child.wait(2)


class Runtime:
    def __init__(self, root, bundle, target, cleanup):
        self.root = root
        self.cleanup = cleanup
        self.name = 'desktop-probe-' + str(os.getpid())
        self.config = root / 'config/herdr'
        self.config.mkdir(parents=True)
        (root / 'state').mkdir()
        (root / '.desktop-test-only').touch()
        self.project = root / 'fixture'
        self.project.mkdir()
        shell = root / 'driver'
        shell.write_text(SHELL)
        shell.chmod(0o700)
        self.agent = root / 'pi'
        self.agent.write_text('#!/bin/sh\n"$HOME/driver"\nexit $?\n')
        self.agent.chmod(0o700)
        self.record = root / '.pi/agent/sessions/probe/test.jsonl'
        self.record.parent.mkdir(parents=True)
        self.record.write_text(json.dumps(dict(type='session',version=3,cwd=str(self.project),id='fixture-native'))+'\n'+
                               json.dumps(dict(type='message',id='one',parentId=None,message=dict(role='user',content='fixture'))) + '\n')
        (self.config/'config.toml').write_text(f'''onboarding = false
[update]
version_check = false
manifest_check = false
[terminal]
default_shell = "/bin/sh"
shell_mode = "non_login"
[experimental]
allow_nested = true
[session]
resume_agents_on_restore = false
[ui.sound]
enabled = false
''')
        self.sock = self.config / 'sessions' / self.name / 'herdr.sock'
        exe = root / 'Contents/MacOS'
        exe.mkdir(parents=True)
        self.cli = exe / 'herdr'
        self.probe = exe / 'probe'
        shutil.copy2(bundle / 'Contents/MacOS/herdr', self.cli)
        shutil.copy2(target / 'examples/window_probe', self.probe)
        shutil.copytree(bundle / 'Contents/Resources/ui', root / 'Contents/Resources/ui')
        self.env = dict(HOME=str(root), PATH='/usr/bin:/bin:/usr/sbin:/sbin', SHELL='/bin/sh',
                        XDG_CONFIG_HOME=str(root/'config'), XDG_STATE_HOME=str(root/'state'),
                        XDG_RUNTIME_DIR=str(root), TERM='xterm-256color', LANG='en_US.UTF-8',
                        HERDR_LOG='off', HERDR_DISABLE_SOUND='1')
        self.server = None

    def run(self, binary, *args, stderr=sp.DEVNULL, **kwargs):
        child = sp.Popen([binary,'--session',self.name,*args],cwd=self.project,
                         env=self.env, stderr=stderr, start_new_session=True, **kwargs)
        self.cleanup.callback(stop,child)
        return child

    def start(self):
        self.server = self.run(self.cli,'server',stdin=sp.DEVNULL,stdout=sp.DEVNULL)
        wait_until(lambda: self.api('ping'), 'private server did not start')
        self.cleanup.callback(self.shutdown,self.server)

    def shutdown(self, child):
        if child.poll() is None and self.server is child:
            try:
                self.api('server.stop')
                child.wait(3)
            except (OSError, AssertionError, sp.TimeoutExpired):
                stop(child)

    def api(self, method, **params):
        assert self.sock.is_relative_to(self.root) and self.name.startswith('desktop-probe-')
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(2)
            s.connect(str(self.sock))
            s.sendall((json.dumps(dict(id='fixture',method=method,params=params))+'\n').encode())
            data = json.loads(s.makefile('rb').readline())
            assert 'result' in data, (method, data.get('error',{}).get('code'))
            return data['result']

    def client(self):
        master,slave = pty.openpty()
        fcntl.ioctl(slave,termios.TIOCSWINSZ,struct.pack('HHHH',40,140,0,0))
        self.cleanup.callback(os.close,master)
        self.tui = self.run(self.cli,'client',stdin=slave,stdout=slave)
        os.close(slave)
        threading.Thread(target=drain,args=(master,),daemon=True).start()
        self.master = master

    def snapshot(self):
        return self.api('session.snapshot')['snapshot']

    def populate(self,count):
        initial = self.snapshot()
        for i in range(len(initial['panes']),count):
            self.api('workspace.create',cwd=str(self.project),label=f'fixture-{i}',focus=i==0)
        rows = wait_until(lambda: self.snapshot()['panes'], 'panes missing')
        assert len(rows) == count
        self.pane = rows[0]['pane_id']
        self.term = rows[0]['terminal_id']
        for n,pane in enumerate(rows):
            tool=self.agent if n==0 else self.root / 'driver'
            self.api('pane.send_text',pane_id=pane['pane_id'],text=str(tool))
            self.api('pane.send_keys',pane_id=pane['pane_id'],keys=['Enter'])
        wait_until(lambda: self.snapshot()['panes'][0].get('agent')=='pi','synthetic pi detection')
        # Detection can precede the shell handing the foreground group to
        # the stub. Pin only the group whose own PTY driver reported a size.
        def started():
            pid=self.current_pid()
            if pid and (self.root/f'size-{pid}').exists():
                self.pid=pid
                return self.size()[0]>1
        wait_until(started,'missing PTY dimensions',12)
        self.report()
        wait_until(lambda: self.snapshot()['agents'],'test report missing')
        print(f'isolated panes={len(rows)} size={self.size()}',flush=True)

    def report(self):
        self.api('pane.report_agent_session',pane_id=self.pane,source='herdr:pi',agent='pi',
                 session_start_source='startup',agent_session_path=str(self.record),seq=1)
        self.api('pane.report_agent', pane_id=self.pane, source='herdr:pi',agent='pi',
                 state='working',agent_session_path=str(self.record),seq=2)

    def current_pid(self):
        row=self.api('pane.process_info',pane_id=self.pane)['process_info']
        return row.get('foreground_process_group_id')

    def size(self):
        vals=tuple(map(int,(self.root / f'size-{self.pid}').read_text().split()))
        if len(vals)!=2:
            raise ValueError()
        return vals

    def window(self, stats=False):
        # Only the explicit probe visibility switch, never user socket overrides.
        if os.environ.get('DESKTOP_PROBE_VISIBLE')=='1':
            self.env['DESKTOP_PROBE_VISIBLE']='1'
        self.env.update(DESKTOP_PROBE_RUNTIME='1', HERDR_DESKTOP_FRAME_STATS='1')
        self.app=self.run(self.probe,stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.PIPE if stats else sp.DEVNULL)

    def step(self,key,expected=None,timeout=10):
        self.app.stdin.write((key+'\n').encode())
        self.app.stdin.flush()
        if key=='q':
            assert self.app.wait(4)==0
            return
        if not select.select([self.app.stdout],[],[],timeout)[0]:
            raise AssertionError('timeout during '+key)
        result=self.app.stdout.readline().decode().strip()
        if expected is not None:
            assert result==expected, ('window step', key, result if key=='0' else 'unexpected', self.app.poll())
        return result

    def owner(self):
        proc=self.run(self.cli,'terminal','session','control',self.term,
                      '--cols','95','--rows','32',stdin=sp.PIPE,stdout=sp.PIPE)
        assert select.select([proc.stdout],[],[],4)[0]
        assert json.loads(proc.stdout.readline())['type']=='terminal.frame'
        threading.Thread(target=drain,args=(proc.stdout.fileno(),),daemon=True).start()
        return proc

    def assert_alive(self):
        assert self.current_pid()==self.pid
        os.kill(self.pid,0)


def main(bundle,target):
    with tempfile.TemporaryDirectory(prefix='my-',dir='/var/tmp') as tmp, contextlib.ExitStack() as cleanup:
        root=Path(tmp).resolve()
        r=Runtime(root,bundle,target,cleanup)
        r.start()
        r.populate(1)
        r.client()
        time.sleep(.6)
        assert r.tui.poll() is None
        before=r.size()
        print('client size=',before,flush=True)
        r.window()
        r.step('a','attached')
        attached=wait_until(lambda: r.size()!=before and r.size(), 'terminal geometry')
        r.step('i')
        wait_until(lambda: (root/'echo').exists(),'missing keyboard input')
        r.step('d','detached')
        wait_until(lambda: r.size()==before,'TUI size did not recover')
        r.assert_alive()
        assert struct.unpack('HHHH',fcntl.ioctl(r.master,termios.TIOCGWINSZ,bytes(8)))[:2]==(40,140)
        print('switch retained PID; PTY size during attach=',attached,'restored=',before,flush=True)
        r.step('a','attached')
        r.step('q')
        wait_until(lambda:r.size()==before,'close did not restore dimensions')
        r.assert_alive()
        r.window()
        r.step('a','attached')
        r.assert_alive()
        r.step('d','detached')
        wait_until(lambda:r.size()==before,'reopen did not restore dimensions')
        print('close and reopen retained PID; TUI geometry restored',flush=True)
        owner=r.owner()
        wait_until(lambda:r.size()==(95,32),'control geometry')
        echoed=(root/'echo').stat().st_size
        r.step('a','attached')
        r.step('i')
        time.sleep(.25)
        assert r.size()==(95,32) and owner.poll() is None
        assert (root/'echo').stat().st_size==echoed
        r.step('d','detached')
        owner.stdin.close()
        assert owner.wait(4)==0
        print('busy controller kept its size and control; observer input ignored',flush=True)
        r.step('1','has-agents')
        r.shutdown(r.server)
        r.step('0','no-agents')
        r.start()
        r.populate(1)
        r.step('1','has-agents')
        r.step('a','attached')
        r.step('q')
        r.assert_alive()
        print('isolated server restart: reconnected and reattached',flush=True)


if __name__=='__main__':
    main(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
