#!/usr/bin/env python3
"""Isolated real WK + release socket + PTY. No user shell, agent, files or clipboard."""
from runtime import Runtime, Path, contextlib, tempfile, time, sys, wait_until
from PIL import Image
import json
import shutil

DRIVER = r'''#!/usr/bin/python3
from pathlib import Path
import os, sys, tty, json
root = Path(os.environ['HOME'])
tty.setraw(0)
pid = str(os.getpgrp())
(root / ('size-'+pid)).write_text('%d %d' % os.get_terminal_size(0))
file = root / '.pi/agent/sessions/probe/test.jsonl'
if '--session' in sys.argv:
    file=Path(sys.argv[-1])
    assert file.parent==root/'.pi/agent/sessions/probe'
    (root/('restored-'+file.stem)).touch()
def screen(value):
    os.write(1, ('\033[?2004h\033[2J\033[H────────────\r\n'+value+'\r\n────────────\033[2;%dH'%(len(value)+1)).encode())
screen('')
while True:
    data=b''
    while not data.endswith(b'\033[201~'):
        part=os.read(0,4096)
        if not part: sys.exit(0)
        data+=part
    assert data==b'\033[200~'+'检查下一步'.encode()+b'\033[201~'
    with (root/('paste-'+file.stem)).open('a') as f: f.write('1')
    screen('其他输入' if (root/'uncertain').exists() else '检查下一步')
    assert os.read(0,1)==b'\r'
    with (root/('enter-'+file.stem)).open('a') as f: f.write('1')
    with file.open('a') as f:
        f.write(json.dumps(dict(type='message',id='sent',parentId='guess' if file.stem=='test' else 'one',
            message=dict(role='user',content='检查下一步')))+'\n')
    screen('')
'''


class Fixture(Runtime):
    def report(self):
        self.hook(self.pane, self.record)

    def hook(self, pane, record):
        self.api('pane.report_agent_session',pane_id=pane,source='herdr:pi',agent='pi',
                 session_start_source='startup',agent_session_path=str(record),seq=1)
        self.api('pane.report_agent',pane_id=pane,source='herdr:pi',agent='pi',
                 state='idle',agent_session_path=str(record),seq=2)

    def state(self, expected, seconds=5):
        end=time.monotonic()+seconds
        while True:
            result=self.step('W')
            if result==expected: return
            if time.monotonic()>end: raise AssertionError((expected,result))
            time.sleep(.07)

    def shot(self, dest, name):
        time.sleep(.065)
        self.step('c','captured')
        image=Image.open(self.root/'window.png').convert('RGB')
        assert image.width>=1450
        image.save(dest/(name+'.png'))
        print('captured',name,flush=True)

    def history(self, key):
        self.step(key,'open')
        self.step('R','history')

    def send(self):
        status=self.step('S')
        assert status=='submitted',status


def main(bundle,target,dest):
    dest.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='my-',dir='/var/tmp') as tmp,contextlib.ExitStack() as cleanup:
        root=Path(tmp).resolve()
        r=Fixture(root,bundle,target,cleanup)
        shutil.copy2(target/'herdr',r.cli)
        shutil.copytree(Path(__file__).resolve().parents[2]/'ui/js',root/'Contents/Resources/ui/js',dirs_exist_ok=True)
        r.env['PATH']=str(root)+':/usr/bin:/bin:/usr/sbin:/sbin'
        r.agent.write_text('#!/bin/sh\n"$HOME/driver" "$@"\nexit $?\n')
        (root/'driver').write_text(DRIVER)
        with r.record.open('a') as f:
            f.write(json.dumps(dict(type='custom',id='guess',parentId='one',customType='prompt-suggest/v1',
                               data=dict(id='next',text='检查下一步',afterEntryId='one')))+'\n')
        for key in 'HFC':
            r.record.with_name(key+'.jsonl').write_text(json.dumps(dict(type='session',version=3,cwd=str(r.project),id='fixture-'+key))+'\n'+
                json.dumps(dict(type='message',id='one',parentId=None,message=dict(role='user',content='历史'+key)))+'\n')
        r.start()
        assert r.api('transcript.capabilities')['submit']
        r.populate(1)
        r.client()
        time.sleep(.5)
        focus=r.snapshot().get('focused_pane_id')
        r.window()
        r.step('m','large')
        r.step('f','front')
        r.step('1','has-agents')
        r.step('L','live')
        time.sleep(.6)
        r.step('G','suggestion')
        r.shot(dest,'suggestion')
        r.step('T','filled')
        assert not (root/'paste-test').exists()
        r.send()
        r.state('sending')
        r.shot(dest,'sending')
        r.state('sent')
        time.sleep(.5)
        assert (root/'enter-test').read_text()=='1'
        r.step('E','unique')
        r.shot(dest,'written')
        (root/'uncertain').touch()
        r.send()
        # An unmatched paste may legitimately wait through the host's full
        # ten-second deadline before the server can report uncertainty.
        r.state('uncertain',13)
        r.shot(dest,'uncertain')
        assert (root/'paste-test').read_text()=='11' and (root/'enter-test').read_text()=='1'
        (root/'uncertain').unlink()
        r.send()
        r.state('busy')
        r.step('V','restored')
        print('busy: restored',flush=True)
        r.api('pane.report_agent',pane_id=r.pane,source='herdr:pi',agent='pi',
              state='blocked',agent_session_path=str(r.record),seq=3)
        r.state('blocked')
        r.step('V','restored')
        assert (root/'paste-test').read_text()=='11'
        r.shot(dest,'blocked')
        print('waiting: draft intact, terminal offered',flush=True)
        r.history('H')
        r.send()
        r.state('resuming')
        r.shot(dest,'resuming')
        wait_until(lambda:(root/'restored-H').exists(),'synthetic resume did not start')
        new=next(p for p in r.snapshot()['panes'] if p['pane_id']!=r.pane)
        r.hook(new['pane_id'],r.record.with_name('H.jsonl'))
        r.state('sent',11)
        assert (root/'enter-H').read_text()=='1'
        print('resumed and submitted once',flush=True)
        assert r.snapshot().get('focused_pane_id')==focus
        r.history('F')
        r.send()
        r.state('resuming')
        # No session hook: an unverified pane must not get the message.
        wait_until(lambda:(root/'restored-F').exists(),'missing unverified fixture')
        r.history('C')
        r.step('D','draft')
        time.sleep(10.2)
        r.step('V','draft')
        assert not (root/'paste-F').exists()
        r.history('F')
        r.state('failed')
        r.shot(dest,'resume_failed')
        value=r.step('V')
        assert value=='restored',(value,r.step('W'))
        r.history('C')
        r.step('V','draft')
        r.send()
        r.state('resuming')
        wait_until(lambda:(root/'restored-C').exists(),'missing closing fixture')
        r.step('q')
        time.sleep(.65)
        assert not (root/'paste-C').exists()
        r.assert_alive()
        print('close: no submission; original foreground alive',flush=True)

    with tempfile.TemporaryDirectory(prefix='my-',dir='/var/tmp') as tmp,contextlib.ExitStack() as cleanup:
        # The old release daemon genuinely has no transcript.capabilities.
        root=Path(tmp).resolve()
        r=Fixture(root,bundle,target,cleanup)
        shutil.copytree(Path(__file__).resolve().parents[2]/'ui/js',root/'Contents/Resources/ui/js',dirs_exist_ok=True)
        r.start()
        r.populate(1)
        r.window()
        r.step('1','has-agents')
        r.step('L','live')
        r.state('readonly')
        r.step('S','disabled')
        r.step('q')
        print('old daemon: read only',flush=True)


if __name__=='__main__':
    main(*map(lambda s:Path(s).resolve(),sys.argv[1:]))
