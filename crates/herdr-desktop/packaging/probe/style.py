#!/usr/bin/env python3
"""Pixel comparison on the probe's own WindowServer window, never the desktop."""
from runtime import Runtime, Path, contextlib, tempfile, time, sys
from PIL import Image, ImageChops
import json


def shot(r, dest, name):
    r.step('r','redrawn')
    time.sleep(.28)
    r.step('c','captured')
    image=Image.open(r.root/'window.png').convert('RGB')
    assert image.width>=1450
    image.save(dest / f'{name}.png')
    return image


def compare(first,second,label):
    w,h=first.size
    assert first.size==second.size, (label,first.size,second.size)
    sx,sy=w/1460,h/900
    changes=ImageChops.difference(first,second)
    # Include the switch itself in full comparisons of identical states.
    for name,area in [('sidebar',(0,0,300,900)), ('title',(300,0,1460,51))]:
        a,b,c,d=area
        part=changes.crop((round(a*sx),round(b*sy),round(c*sx),round(d*sy)))
        print(label,name,'delta=',sum(p!=(0,0,0) for p in part.get_flattened_data()),'bounds=',part.getbbox(),flush=True)
        # Two animated busy indicators; the active segment changes only when
        # comparing different modes, never on a round-trip in the same mode.
        if name=='sidebar':
            for y in (227,814):
                part.paste((0,0,0),(round(15*sx),round((y-10)*sy),round(33*sx),round((y+10)*sy)))
        elif label=='chat vs terminal':
            part.paste((0,0,0),(round(1004*sx),0,round(1114*sx),part.height))
        assert part.getbbox() is None,(label,name,part.getbbox())


def main(bundle,target,dest):
    dest.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='my-',dir='/var/tmp') as tmp,contextlib.ExitStack() as cleanup:
        root=Path(tmp).resolve()
        sample=Path(__file__).resolve().parents[2]/'src/platform/macos/paint/sample.txt'
        (root/'sample').write_bytes(sample.read_text().rstrip().replace('\\e','\x1b').replace('\n','\r\n').encode())
        r=Runtime(root,bundle,target,cleanup)
        (r.project/'example.md').write_text('# Synthetic project')
        with r.record.open('a') as file:
            file.write(json.dumps(dict(type="session_info",id="name",parentId="one",
                                       name="预约流程与冲突处理"))+'\n')
        r.start()
        r.populate(1)
        r.window()
        r.step('k','chat-ready')
        r.step('m','large')
        r.step('f','front')
        r.step('l','theme')
        # Wait until WindowServer finishes the stage transition (the window
        # can briefly be scaled by 1 point immediately after orderFront).
        time.sleep(1.5)
        first=shot(r,dest,'chat-before')
        r.step('a','attached')
        light=shot(r,dest,'light')
        r.step('d','detached')
        back=shot(r,dest,'back-to-chat')
        r.step('a','attached')
        again=shot(r,dest,'chat-to-terminal')
        compare(first,back,'chat roundtrip')
        compare(light,again,'terminal roundtrip')
        compare(first,light,'chat vs terminal')
        r.step('n','theme')
        dark=shot(r,dest,'dark')
        assert dark.getpixel((400,50))!=light.getpixel((400,50))
        r.step('l','theme')
        r.step('p','panel')
        shot(r,dest,'panel')
        r.step('p','panel')
        time.sleep(.35)
        r.step('z','zoomed')
        r.step('z','zoomed')
        zoom=shot(r,dest,'zoom-125')
        compare(light,zoom,'zoom vs terminal')
        r.step('q')
        r.assert_alive()


if __name__=='__main__':
    main(Path(sys.argv[1]),Path(sys.argv[2]),Path(sys.argv[3]))
