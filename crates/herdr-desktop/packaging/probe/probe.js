// Test-only page. Not a fallback for missing production resources.
const call = (method, params = {}) => webkit.messageHandlers.host.postMessage({method, params});
const show = state => document.title = document.querySelector("output").textContent = state;
window.hostReceive = batch => { if (batch.some(e=>e.event==="app.command")) show("command"); };
try {
    const init = await call('app.init');
    if (!(await call('prefs.set', {patch:{probe:true}})).ok) throw Error();
    if (!(await call('app.init')).result.prefs.probe) throw Error();
    if (!(await call('theme.set', {theme:"auto",effective:"dark"})).ok) throw Error();
    if ((await call('theme.set', {theme:"auto",effective:"invalid"})).ok) throw Error();
    if (!(await call('window.zoom')).ok) throw Error();
    if ((await call('window.drag')).ok) throw Error(); // no active mouse
    if ((await call('clipboard.write',{text:123})).ok) throw Error();
    const imgData = await call('files.read', {path:'~/pixel.bin'});
    if (imgData.result.format !== 'image' || !imgData.result.url.startsWith('app-file://')) throw Error();
    const img = new Image();
    img.src = imgData.result.url;
    await img.decode();
    if(img.naturalWidth!==1) throw Error();
    const bad = await call('app.openUrl', {url:'file:///forbidden'});
    const move = await call('project.move', {});
    if (!init.ok || bad.ok || move.error.code!=='unsupported') throw Error();
    const child = document.createElement("iframe");
    child.srcdoc = '<p>isolated</p>';
    const loaded = new Promise(resolve=>child.onload=resolve);
    document.body.appendChild(child);
    await loaded;
    const other = await child.contentWindow.webkit.messageHandlers.host.postMessage({method:"app.init",params:{}});
    if (other.ok || other.error.code!=='denied') throw Error();
    const paths = await call('files.resolve', { paths:['~/Contents/Resources/ui/probe.js', '~/not-here'] });
    if (!paths.ok || paths.result.entries[1] !== null) throw Error();
    const file = paths.result.entries[0];
    const content = await call('files.read', {path:file.path});
    if (content.result.format !== 'text') throw Error();
    if (!(await call('files.watch', {paths:[file.path]})).ok) throw Error();
    if (!(await call('files.watch', {paths:[]})).ok) throw Error();
    show("ready");
} catch { show("failed"); }
