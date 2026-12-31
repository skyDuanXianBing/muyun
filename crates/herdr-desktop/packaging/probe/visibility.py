#!/usr/bin/env python3
"""Passive window: mini and cover use native visibility. Locked desktops can
use locked-mini (native), or out (override occlusion + real orderOut/in).
Only the synthetic test window is captured, never its cover."""
from send import Fixture, DRIVER, Path, contextlib, tempfile, time, sys, wait_until
from runtime import sp, stop
from PIL import Image, ImageStat


def check(bundle,target,dest,mode):
    with tempfile.TemporaryDirectory(prefix='my-',dir='/var/tmp') as tmp, contextlib.ExitStack() as cleanup:
        root=Path(tmp).resolve()
        r=Fixture(root,bundle,target,cleanup)
        # Hold the echo only until an actual WebKit hidden event, so the window
        # is definitely hidden *during* submission. Keep the server's deadlines.
        driver=DRIVER.replace("    screen('其他输入'", "    import time\n    while not (root/'allow').exists(): time.sleep(.03)\n    screen('其他输入'")
        (root/'driver').write_text(driver.replace("parentId='guess' if file.stem=='test' else 'one'", "parentId='one'"))
        if mode in ('cover','out','locked'): (root/'uncertain').touch()
        r.env['DESKTOP_PROBE_VISIBLE']='1' if mode.startswith('out') else '0'
        r.start()
        r.populate(1)
        r.client()
        time.sleep(.5)
        r.window()
        r.step('f','front')
        r.step('1','has-agents')
        r.step('L','live')
        r.step('k','chat-ready')
        frame=r.step('e').split()
        print(mode,'initial',r.step('y'),r.step('Y'),flush=True)
        r.step('Y','hidden' if mode.startswith('locked') else 'visible')
        r.send()
        wait_until(lambda:(root/'paste-test').exists(),'missing paste')
        r.step('A','pending')
        if mode in ('locked-mini','mini'):
            r.step('j','minimizing')
            time.sleep(.6)
            if r.step('y')!='mini' and mode=='locked-mini':
                print('locked-mini: AppKit did not enter miniaturized state; not verified',flush=True)
                (root/'allow').touch()
                time.sleep(10.25)
                r.assert_alive()
                print('locked: submission completed',r.step('A'),r.step('W'),flush=True)
                assert r.step('A')=='settled'
                assert (root/'paste-test').read_text()=='1' and (root/'enter-test').read_text()=='1'
                r.step('q')
                return
            wait_until(lambda:r.step('y')=='mini','AppKit did not minimize')
        elif mode.startswith('out'):
            r.step('o','ordered-out')
        elif mode=='cover':
            cover=sp.Popen([target/'cover',*frame],env=r.env,stdin=sp.PIPE,stdout=sp.DEVNULL,stderr=sp.DEVNULL)
            cleanup.callback(stop,cover)
        wait_until(lambda:r.step('Y')=='hidden','WK did not become hidden',4)
        print(mode,'hidden',r.step('y'),r.step('Y'),flush=True)
        (root/'allow').touch()
        time.sleep(10.25)
        r.assert_alive()
        print(mode,'before reveal',r.step('y'),r.step('Y'),r.step('A'),r.step('W'),flush=True)
        if mode=='locked':
            assert r.step('A')=='settled' and not (root/'enter-test').exists()
            assert (root/'paste-test').read_text()=='1'
            r.step('q')
            return
        if mode in ('mini','locked-mini'):
            r.step('u','revealing')
            if mode=='locked-mini':
                wait_until(lambda:r.step('y')!='mini','AppKit did not restore')
                time.sleep(.5)
                print(mode,'restored',r.step('y'),r.step('Y'),r.step('W'),r.step('A'),flush=True)
                assert r.step('A')=='settled'
                assert (root/'paste-test').read_text()=='1' and (root/'enter-test').read_text()=='1'
                r.step('q')
                return
        elif mode.startswith('out'): r.step('f','front')
        else:
            cover.stdin.close()
            assert cover.wait(3)==0
        start=time.monotonic()
        wait_until(lambda:r.step('y')=='visible','AppKit window still occluded',4)
        shown=time.monotonic()
        # The AppKit order request is asynchronous; measure the first WK
        # visible sample, then check the very first status and pixels.
        wait_until(lambda:r.step('Y')=='visible','WK still hidden after AppKit reveal',.5)
        visible=time.monotonic()
        state=r.step('W')
        busy=r.step('A')
        r.step('c','captured')
        elapsed=time.monotonic()-shown
        im=Image.open(root/'window.png').convert('RGB')
        im.save(dest/(mode+'-revealed.png'))
        w,h=im.size
        contrast=max(ImageStat.Stat(im.crop((int(.025*w),int(.1*h),int(.25*w),int(.8*h)))).stddev)
        result='uncertain' if mode in ('cover','out') else 'sent'
        body=(root/'paste-test').read_text()
        enter=(root/'enter-test').read_text() if (root/'enter-test').exists() else ''
        print(mode,'native reveal ms',round((shown-start)*1000),'sample ms',round(elapsed*1000),
              'WK visible ms',round((visible-shown)*1000),'status',state,busy,'contrast',round(contrast,1),'pastes',len(body),'returns',len(enter),flush=True)
        assert body=='1' and enter==('' if mode in ('cover','out') else '1')
        if state!=result or contrast<4:
            time.sleep(1)
            print(mode,'after 1s',r.step('y'),r.step('Y'),r.step('W'),r.step('A'),flush=True)
            r.step('c','captured')
            Image.open(root/'window.png').save(dest/(mode+'-late.png'))
        assert state==result and busy=='settled' and contrast>4
        r.step('q')
        r.assert_alive()


if __name__=='__main__':
    bundle,target,dest=[Path(p).resolve() for p in sys.argv[1:4]]
    dest.mkdir(parents=True,exist_ok=True)
    for mode in sys.argv[4:] or ['mini','cover']:
        check(bundle,target,dest,mode)
