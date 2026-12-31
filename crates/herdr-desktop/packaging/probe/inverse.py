#!/usr/bin/env python3
"""Real default inverse, explicit neutral fills and color through the server."""
import base64
import json
import select
import subprocess
from runtime import Runtime, Path, contextlib, tempfile, time, sys
from style import shot

SAMPLE = [
    'Select a command',
    '',
    '\x1b[7m  1. 继续当前会话      \x1b[0m',
    '  2. 新建会话',
    '  3. 返回',
    '',
    '\x1b[7m \x1b[0m  反色空格光标',
    '\x1b[7mX\x1b[0m  反色字符光标',
    '',
    '\x1b[48;2;55;55;55;38;2;255;255;255m  用户输入：整理预约流程文档\x1b[K\x1b[0m',
    '\x1b[48;2;240;240;240;38;2;0;0;0m  浅灰底用户输入\x1b[K\x1b[0m',
    '\x1b[48;2;27;47;34;38;2;255;255;255m  + 添加一行\x1b[K\x1b[0m',
    '\x1b[48;2;122;41;54;38;2;255;255;255m  - 删去一行\x1b[K\x1b[0m',
    '',
    '\x1b[7m 反色块 inverse \x1b[0m',
]


def verify(image, theme):
    def color(row):
        pos=(round(324*image.width/1460),round((70+row*20)*image.height/900))
        return image.getpixel(pos)

    def luminance(rgb):
        c=[n/255 for n in rgb]
        return sum((x/12.92 if x<=.04045 else ((x+.055)/1.055)**2.4)*w
                   for x,w in zip(c,[.2126,.7152,.0722]))

    page=luminance(color(1))
    inverse=luminance(color(2))
    ratio=(max(page,inverse)+.05)/(min(page,inverse)+.05)
    print(theme,'page/menu/space/cell/fill/green/red=',[color(i) for i in [1,2,6,7,9,11,12]],
          'ratio=',round(ratio,2),flush=True)
    assert ratio>=4.5 and (inverse<page)==(theme=='light')
    # Compositor color conversion/dithering can vary by a couple of levels.
    for row in (6,7,14):
        assert max(abs(a-b) for a,b in zip(color(2),color(row)))<=3
    assert abs(luminance(color(9 if theme=='light' else 10))-page)<.2
    assert color(11)[1]>color(11)[0] and color(12)[0]>color(12)[1]


def main(bundle,target,dest):
    dest.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='my-',dir='/var/tmp') as tmp,contextlib.ExitStack() as cleanup:
        root=Path(tmp).resolve()
        (root/'sample').write_bytes(('\r\n'.join(SAMPLE)+'\r\n').encode())
        r=Runtime(root,bundle,target,cleanup)
        r.start()
        r.populate(1)
        p=r.run(r.cli,'terminal','session','control',r.term,'--cols','100','--rows','25',
                stdin=subprocess.PIPE,stdout=subprocess.PIPE)
        assert select.select([p.stdout],[],[],4)[0]
        frame=base64.b64decode(json.loads(p.stdout.readline())['bytes'])
        print('default inverse pairs=',frame.count(b'38;2;0;0;0;48;2;255;255;255'),
              'SGR7=',frame.count(b'\x1b[7m'),flush=True)
        p.stdin.close()
        assert p.wait(3)==0
        r.window()
        r.step('a','attached')
        r.step('m','large')
        r.step('f','front')
        time.sleep(1.3)
        for key,theme in [('l','light'),('n','dark')]:
            r.step(key,'theme')
            verify(shot(r,dest,theme),theme)
        r.step('q')
        r.assert_alive()


if __name__=='__main__':
    main(Path(sys.argv[1]),Path(sys.argv[2]),Path(sys.argv[3]))
