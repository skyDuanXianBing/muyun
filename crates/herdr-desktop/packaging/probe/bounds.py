#!/usr/bin/env python3
"""Check composed window pixels, not an individual view cache. macOS only."""
from runtime import Runtime, Path, contextlib, tempfile, time, sys, shutil
from PIL import Image, ImageStat


def verify(r, label, dest):
    # Exercise the user's trigger: invalidate the entire parent, not just cells.
    r.step('r','redrawn')
    time.sleep(.075)
    area=r.step('b')
    assert area not in ('hidden','obscured'),(label,area)
    width,height,left,top,cols=map(int,area.split())
    assert left>200 and top>35, (label,left,top)
    r.step('c','captured')
    with Image.open(r.root / 'window.png') as png:
        im=png.convert('RGB')
    assert im.width>=width*.9 and im.height>=height*.9, 'window not in current stage'
    def contrast(rect):
        box=tuple(round(v*scale) for v,scale in zip(rect,[im.width/width,im.height/height]*2))
        return round(max(ImageStat.Stat(im.crop(box)).stddev),1)
    # White terminal and title backgrounds may legitimately coincide; the
    # project labels and title text must still have substantial local contrast.
    side=contrast((12,48,left-8,245))
    title=contrast((left+8,5,left+180,top-2))
    assert min(side,title)>4, (label,side,title)
    if dest:
        im.save(dest / f'{label}.png')
    print(f'{label}: window={width}x{height} canvas={left},{top}+{cols} contrast={side}/{title}',flush=True)
    return cols


def main(bundle,target,dest):
    if dest:
        dest.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="my-",dir="/var/tmp") as tmp,contextlib.ExitStack() as cleanup:
        r=Runtime(Path(tmp).resolve(),bundle,target,cleanup)
        r.start()
        r.populate(1)
        r.window()
        r.step('a','attached')
        r.step('f','front')
        time.sleep(.6)
        verify(r,'terminal',dest)
        r.step('z','zoomed')
        verify(r,'zoom',dest)
        r.step('w','resized')
        time.sleep(.3)
        whole=verify(r,'resize',dest)
        r.step('p','panel')
        time.sleep(.35)
        panel=verify(r,'panel',dest)
        r.step('g','grip')
        time.sleep(.25)
        moved=verify(r,'split',dest)
        assert panel<moved<whole
        r.step('p','panel')
        time.sleep(.25)
        r.step('h','hidden')
        r.step('v','visible')
        verify(r,'restored',dest)
        r.step('t','toggled')
        time.sleep(1.5)
        verify(r,'fullscreen',dest)
        r.step('t','toggled')
        time.sleep(1.5)
        for i in range(20):
            r.step('d','detached')
            r.step('a','attached')
            verify(r, f'switch-{i+1}',dest if i==19 else None)
        r.step('q')
        r.assert_alive()


if __name__=='__main__':
    main(Path(sys.argv[1]),Path(sys.argv[2]),Path(sys.argv[3]) if len(sys.argv)>3 else None)
