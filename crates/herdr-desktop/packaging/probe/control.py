#!/usr/bin/env python3
"""Smoke-test the standalone JSONL probe using only a disposable local service."""
import json
import select
import socket
import subprocess as sp
from PIL import Image
from runtime import Path, contextlib, tempfile, sys, time, wait_until, stop
from send import Fixture, DRIVER


def front():
    return sp.check_output(['/usr/bin/lsappinfo','front'],stderr=sp.DEVNULL).strip()


def main(bundle,target,probe):
    with tempfile.TemporaryDirectory(prefix='my-',dir='/var/tmp') as tmp,contextlib.ExitStack() as cleanup:
        root=Path(tmp).resolve()
        r=Fixture(root,bundle,target,cleanup)
        (root/'driver').write_text(DRIVER.replace("parentId='guess' if file.stem=='test' else 'one'", "parentId='one'"))
        config=root/'.config/herdr'
        config.mkdir(parents=True)
        with socket.socket(socket.AF_UNIX) as fake:
            fake.bind(str(config/'herdr.sock'))
            (root/'alias').symlink_to(config/'herdr.sock')
            for path in ['relative',config/'herdr.sock',root/'alias']:
                denied=sp.run([probe],env={**r.env,'MUYUN_PROBE_SOCKET':str(path)},input=b'',capture_output=True,timeout=3)
                assert denied.returncode!=0 and b'test socket' in denied.stderr
        r.start()
        r.populate(1)
        r.client()
        time.sleep(.6)
        original=front()
        child=sp.Popen([probe],env={**r.env,'MUYUN_PROBE_SOCKET':str(r.sock)},stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.DEVNULL,text=True)
        cleanup.callback(stop,child)
        def call(**cmd):
            print(json.dumps(cmd),file=child.stdin,flush=True)
            assert select.select([child.stdout],[],[],8)[0], 'no reply'
            line=child.stdout.readline()
            assert line, ('no output',child.poll())
            return json.loads(line)
        wait_until(lambda:call(js="!!document.querySelector('.agent')") is True,'missing session',8)
        assert call(js="document.querySelector('.agent').click()") is None
        wait_until(lambda:call(js="!!document.querySelector('#input:enabled')") is True,'missing input')
        assert call(js="(async()=>{const el=document.querySelector('#input');el.value='检查下一步';el.dispatchEvent(new Event('input',{bubbles:true}));document.querySelector('#send').click();return {clicked:true}})()") == {'clicked':True}
        wait_until(lambda:(root/'enter-test').exists(),'missing synthetic Enter')
        assert (root/'enter-test').read_text()=='1'
        wait_until(lambda:call(js="document.querySelectorAll('.msg.user').length===2 && !document.querySelector('.sending,.sent-err')") is True,'missing sent state')
        assert call(shot='relative.png')['ok'] is False
        print('visibility:',call(js="document.visibilityState"),flush=True)
        assert call(shot=str(root/'self.png'))=={'ok':True}
        with Image.open(root/'self.png') as im:
            print('capture size:',im.size)
            assert im.width>=1000 and im.height>=600
            low,high=im.convert('L').crop((80,160,im.width-100,im.height-150)).getextrema()
            assert high-low>30
        assert original and original==front(), 'front application changed'
        assert call(quit=True)=={'ok':True}
        assert child.wait(4)==0
        print('default/alias refusal, DOM click, native send, screenshot, foreground, quit passed')


if __name__=='__main__':
    main(*(Path(s).resolve() for s in sys.argv[1:]))
