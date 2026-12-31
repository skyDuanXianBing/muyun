#!/opt/homebrew/bin/python3
"""给 README 拍图：真窗口，页面接内置的演示数据，不连用户后台，不读真实会话。
用法：shots.py <Muyun.app> <target/release> <输出目录>
需要先编好测试探针（cargo build --release -p herdr-desktop --example window_probe）和 Pillow。"""
import contextlib, io, json, os, select, shutil, subprocess as sp, sys, tempfile, time
from pathlib import Path

here = Path(__file__).resolve().parent
ui = here.parents[1] / 'ui'
sys.path.insert(0, str(here.parent / 'probe'))
from runtime import Runtime, stop, wait_until  # noqa: E402
from PIL import Image  # noqa: E402

LIMIT = 500 * 1024
SIZE = dict(w=1360, h=850)


def dress(dest):
    """页面换成当前源码，数据源换成演示宿主；别的都不动。"""
    shutil.rmtree(dest); dest.mkdir()
    for name in ('css', 'js', 'vendor'): shutil.copytree(ui / name, dest / name)
    shutil.copy2(ui / 'index.html', dest)
    shutil.copytree(ui / 'mock', dest / 'showcase')
    shutil.copy2(here / 'showcase.js', dest / 'showcase/showcase.js')
    (dest / 'showcase/draft-bar.js').write_text('export const mountDraftBar = () => () => {};\n')
    bridge = dest / 'js/bridge/index.js'
    text, old = bridge.read_text(), "native ? await import('./native.js') : await import('../../mock/index.js')"
    assert text.count(old) == 1, '通道的写法变了，请同步这里'
    bridge.write_text(text.replace(old, "await import('../../showcase/showcase.js')"))


def main(bundle, target, out):
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='mr-', dir='/var/tmp') as tmp, contextlib.ExitStack() as cleanup:
        root = Path(tmp).resolve()
        r = Runtime(root, bundle, target, cleanup)
        dress(root / 'Contents/Resources/ui')
        r.start()
        app = sp.Popen([r.probe], env={**r.env, 'MUYUN_PROBE_SOCKET': str(r.sock)}, stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.DEVNULL, text=True)
        cleanup.callback(stop, app)

        def cmd(**v):
            print(json.dumps(v), file=app.stdin, flush=True)
            assert select.select([app.stdout], [], [], 20)[0], '窗口没有回应'
            return json.loads(app.stdout.readline())
        js = lambda code: cmd(js=code)
        ready = lambda code, why: wait_until(lambda: js(f'Boolean({code})') is True, why, 15)
        q = lambda s: f'document.querySelector({json.dumps(s)})'

        def click(selector, text=''):
            find = f'[...document.querySelectorAll({json.dumps(selector)})].find(n=>n.textContent.includes({json.dumps(text)}))'
            ready(find, f'找不到 {selector} {text}'); js(f'({find}.click(),1)'); time.sleep(.35)

        def command(name): js(f"(demo.emit('app.command',{{command:{json.dumps(name)}}}),1)"); time.sleep(.4)
        def session(sid): js(f'(demo.open({json.dumps(sid)}),1)'); ready(q('#rows .msg'), '会话没打开'); time.sleep(.6)

        def theme(name):
            js(f"(async()=>{{(await import(new URL('js/theme.js',document.baseURI).href)).setTheme('{name}');return 1}})()"); time.sleep(.8)

        def shot(name, box=None):
            """box 是要留下的网页区域（点）。"""
            js("(document.activeElement?.matches('input,textarea')||document.activeElement?.blur(),1)")
            time.sleep(.5)
            raw = root / f'{name}.png'
            result = cmd(shot=str(raw)); assert result.get('ok'), result
            image = Image.open(raw).convert('RGBA')
            if box:
                k = image.width / SIZE['w']
                image = image.crop([round(n * k) for n in box])
            for quality in (92, 85, 75):
                data = io.BytesIO(); image.save(data, 'WEBP', quality=quality, method=6)
                if data.tell() <= LIMIT: break
            assert data.tell() <= LIMIT, name
            (out / f'{name}.webp').write_bytes(data.getvalue())
            print(name, image.size, data.tell() // 1024, 'KB', flush=True)

        ready('globalThis.demo&&' + q('#agents .agent'), '页面没起来')
        cmd(perf=dict(op='size', **SIZE)); time.sleep(.5)
        for p in ('shift',): click(f'#tree [data-do=proj][data-id={p}]')
        click('#agents .fold[data-id=shift]', '门店排班')
        session('s1')
        for mode in ('light', 'dark'):
            theme(mode); shot(f'main-{mode}')
        theme('light')
        width = js(f"{q('#side')}.getBoundingClientRect().width")
        shot('sidebar', (0, 0, width, SIZE['h']))

        session('s1'); command('changes')
        click('.c-list .go', 'services.py'); ready(q('.diffs'), '改动没出来'); shot('changes')

        session('g1'); click('#log .flink', 'docs/预约流程.md')
        ready(q('#panel .diagram img'), '图没画好'); shot('preview')
        js("([...document.querySelectorAll('#log h2')].find(n=>n.textContent.includes('上周')).scrollIntoView(),1)")
        click('#log .flink', 'reports/每周入座率.csv'); ready(q('#log .diagram img'), '图表没画好'); shot('charts')

        command('toggle-panel'); session('s4')
        command('palette'); ready(q('#pop .find input'), '命令面板没开'); shot('palette')
        js("(document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true})),document.querySelector('dialog[open]')?.close(),1)")
        session('h2'); click('[data-key=ctl-model]'); shot('model', (width, 560, SIZE['w'], SIZE['h']))
        assert cmd(quit=True)['ok'] and app.wait(5) == 0
    print('窗口已关', flush=True)


if __name__ == '__main__':
    main(*(Path(s).resolve() for s in sys.argv[1:4]))
