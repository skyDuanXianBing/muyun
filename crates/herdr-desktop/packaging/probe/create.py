#!/usr/bin/env python3
"""A test-only login shell, three synthetic tools and an isolated named daemon."""
from send import Fixture, Path, contextlib, tempfile, time, sys, wait_until, json, shutil
from pressure import processes

TEXT = "-核对引号 ' \" $HOME `echo example`\n第二行：--no-mac 和 --shell"
DRIVER = r'''#!/usr/bin/python3
import os,sys,time,tty
from pathlib import Path
root=Path(os.environ['HOME'])
name=sys.argv[1]
with (root/'count').open('a') as f:f.write(name+'\n')
assert sys.argv[2:]==['--',"-核对引号 ' \" $HOME `echo example`\n第二行：--no-mac 和 --shell"]
assert not any(k.startswith('MUYUN_') for k in os.environ)
assert os.environ.get('TEST_LOGIN')=='1' and os.environ.get('TEST_INTERACTIVE')=='1'
assert Path.cwd()==root/'fixture'
if name=='codex':assert os.environ.get('TEST_FUNCTION')=='yes'
tty.setraw(0)
(root/('started-'+name)).touch()
os.write(1,'\033[2J\033[H请确认是否信任这个文件夹\r\n\r\n  1. 信任并继续\r\n  2. 返回\r\n'.encode())
while not (root/('exit-'+name)).exists():time.sleep(.05)
'''


def level(r, wanted, seconds=8):
    end=time.monotonic()+seconds
    while True:
        value=r.step('Z')
        if value==wanted:return
        if time.monotonic()>end:
            print('expected',wanted,'saw',value,'panes',len(r.snapshot()['panes']),
                  'agents',len(r.snapshot()['agents']),'started',len(list(r.root.glob('started-*'))),
                  'launches', (r.root/'count').exists(),flush=True)
            raise AssertionError(wanted)
        time.sleep(.08)


def prepare(r,target):
    root=r.root
    if len(sys.argv)==5:
        # Optional unmerged reader/server build lacks the desktop-tags command.
        # Keep the bundled exporter; route everything else to that build.
        core=root/'core'
        core.mkdir()
        shutil.copy2(Path(sys.argv[4]).resolve(),core/'herdr')
        r.cli.rename(root/'exporter')
        r.cli.write_text('#!/bin/sh\nif [ "$3" = desktop-tags ]; then exec "$HOME/exporter" "$@"; fi\nexec "$HOME/core/herdr" "$@"\n')
        r.cli.chmod(0o700)
    else:
        shutil.copy2(target/'herdr',r.cli)
    shutil.copytree(Path(__file__).resolve().parents[2]/'ui/js',root/'Contents/Resources/ui/js',dirs_exist_ok=True)
    config=r.config/'config.toml'
    config.write_text(config.read_text().replace('resume_agents_on_restore = false','resume_agents_on_restore = true'))
    r.record.unlink()
    r.env.update(SHELL='/bin/zsh',ZDOTDIR=str(root),TMPDIR=str(root),PATH=str(root)+':/usr/bin:/bin:/usr/sbin:/sbin')
    (root/'.zprofile').write_text('export TEST_LOGIN=1\n')
    (root/'.zshrc').write_text('''export TEST_INTERACTIVE=1
export PATH="$HOME:/usr/bin:/bin"
HISTFILE="$HOME/.test-history"
SAVEHIST=200
setopt INC_APPEND_HISTORY
codex() { TEST_FUNCTION=yes "$HOME/codex" "$@"; }
''')
    (root/'driver').write_text(DRIVER)
    for source in ['pi','codex','cc101','claude']:
        tool=root/source
        if source=='cc101':tool.write_text('#!/bin/sh\nexec "$HOME/claude" "$@"\n')
        else:tool.write_text('#!/bin/sh\n"$HOME/driver" '+('cc101' if source=='claude' else source)+' "$@"\nexit $?\n')
        tool.chmod(0o700)


def clean_state(r):
    saved=list(r.config.rglob('session.json'))
    logs=[p for p in r.root.rglob('*.log') if p.is_file()]
    history=list(r.root.glob('.test-history*'))
    for f in saved+logs+history:
        assert '核对引号'.encode() not in f.read_bytes() and b'echo example' not in f.read_bytes()
    print('checked: snapshots',len(saved),'logs',len(logs),'history',len(history),flush=True)
    return len(saved)


def children(app):
    return {pid for pid,(parent,_,_) in processes().items() if parent==app.pid}


def main(bundle,target,dest):
    dest.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='my-',dir='/var/tmp') as tmp,contextlib.ExitStack() as cleanup:
        root=Path(tmp).resolve()
        r=Fixture(root,bundle,target,cleanup)
        prepare(r,target)
        r.start()
        r.api('workspace.create',cwd=str(r.project),label='项目示例',focus=True)
        r.client()
        time.sleep(.6)
        focus=r.snapshot()['focused_pane_id']
        assert focus
        r.window()
        r.step('m','large')
        r.step('f','front')
        r.step('N','new')
        level(r,'new')
        r.shot(dest,'new')
        r.step('U','checked')
        level(r,'rejected')
        assert len(r.snapshot()['panes'])==1
        r.shot(dest,'reserved')
        r.step('I','clicked')
        level(r,'launching')
        r.shot(dest,'starting')
        level(r,'provisional')
        wait_until(lambda:(root/'started-pi').exists(),'pi arguments, cwd or login checks')
        assert (root/'count').read_text()=='pi\n'
        assert len(r.snapshot()['panes'])==2 and r.snapshot()['focused_pane_id']==focus
        r.shot(dest,'temporary')
        row=next(p for p in r.snapshot()['panes'] if p['pane_id']!=focus)
        pane=row['pane_id']
        r.api('pane.report_agent_session',pane_id=pane,source='herdr:pi',agent='pi',session_start_source='startup',agent_session_path=str(r.record),seq=1)
        r.api('pane.report_agent',pane_id=pane,source='herdr:pi',agent='pi',state='blocked',agent_session_path=str(r.record),seq=2)
        assert r.api('pane.get',pane_id=pane)['pane']['agent_status']=='blocked'
        level(r,'waiting')
        r.shot(dest,'waiting')
        before=children(r.app)
        r.step('a','attached')
        time.sleep(.35)
        control=children(r.app)-before
        assert control
        r.shot(dest,'terminal')
        r.record.write_text(json.dumps(dict(type='session',version=3,cwd=str(r.project),id='fixture-new'))+'\n'+
            json.dumps(dict(type='message',id='one',parentId=None,message=dict(role='user',content=TEXT)))+'\n')
        r.api('pane.report_agent',pane_id=pane,source='herdr:pi',agent='pi',state='idle',agent_session_path=str(r.record),seq=3)
        r.step('B','formal')
        assert control <= children(r.app)
        r.step('d','detached')
        level(r,'ready')
        r.shot(dest,'formal')
        print('provisional -> formal: same control, same focused pane',flush=True)
        for source,key in [('codex','J'),('cc101','K')]:
            r.step('N','new')
            level(r,'new')
            r.step(key,'clicked')
            level(r,'provisional')
            wait_until(lambda:(root/('started-'+source)).exists(),source+' arguments, cwd or login checks')
            assert r.snapshot()['focused_pane_id']==focus
            print(source,'args, cwd, env, background passed',flush=True)
        (root/'exit-cc101').touch()
        time.sleep(.9)
        shell=next(p for p in r.snapshot()['panes'] if p['pane_id'] not in [focus,pane] and not p.get('agent'))
        r.api('pane.send_input',pane_id=shell['pane_id'],text='touch "$HOME/shell-ready"',keys=['Enter'])
        wait_until(lambda:(root/'shell-ready').exists(),'agent exit did not return to shell')
        original={p['terminal_id'] for p in r.snapshot()['panes']}
        (root/'pi').write_text('#!/bin/sh\nexit 127\n')
        r.step('N','new')
        r.step('I','clicked')
        level(r,'failed')
        r.step('X','kept')
        assert {p['terminal_id'] for p in r.snapshot()['panes']}==original
        assert r.snapshot()['focused_pane_id']==focus
        r.shot(dest,'failed')
        r.step('q')
        # Only the isolated fake Pi can receive the normal resume plan.
        (root/'pi').write_text('''#!/bin/sh
if [ "$#" = 2 ] && [ "$1" = --session ] && [ "$2" = "$HOME/.pi/agent/sessions/probe/test.jsonl" ]; then
    touch "$HOME/normal-resume"
    exec /bin/cat
fi
touch "$HOME/wrong-resume"
exit 127
''')
        r.shutdown(r.server)
        assert clean_state(r)>0
        assert (root/'count').read_text().splitlines()==['pi','codex','cc101']
        r.start()
        r.client()
        wait_until(lambda:(root/'normal-resume').exists(),'no native resume for known Pi session',9)
        assert not (root/'wrong-resume').exists()
        time.sleep(.6)
        assert len(r.snapshot()['panes'])==len(original)
        assert (root/'count').read_text().splitlines()==['pi','codex','cc101']
        print('restart: known Pi resumed by reference, no first prompt replay, original panes retained',flush=True)


if __name__=='__main__':
    main(*map(lambda s:Path(s).resolve(),sys.argv[1:4]))
