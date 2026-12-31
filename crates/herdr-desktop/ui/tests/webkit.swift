// 在系统 WebView（WKWebView）里检查页面：应用真正的运行环境。
// 用法：swift tests/webkit.swift <ui 目录> [截图目录]
// 窗口放在屏幕外，不抢焦点。第一轮用演示数据，第二轮用一个最小的宿主检查原生通道。
import AppKit
import WebKit

let ui = URL(fileURLWithPath: CommandLine.arguments[1]).standardizedFileURL
let shots = CommandLine.arguments.count > 2 ? URL(fileURLWithPath: CommandLine.arguments[2]) : nil

func samplePDF() -> Data {
    let data = NSMutableData()
    var box = CGRect(x: 0, y: 0, width: 595, height: 842)
    let ctx = CGContext(consumer: CGDataConsumer(data: data)!, mediaBox: &box, nil)!
    ctx.beginPDFPage(nil)
    NSGraphicsContext.current = NSGraphicsContext(cgContext: ctx, flipped: false)
    ("上周高峰说明" as NSString).draw(at: CGPoint(x: 60, y: 740), withAttributes: [.font: NSFont.systemFont(ofSize: 30)])
    ctx.endPDFPage(); ctx.closePDF()
    return data as Data
}

final class Files: NSObject, WKURLSchemeHandler {
    static let types = ["html": "text/html", "js": "text/javascript", "css": "text/css", "woff2": "font/woff2"]
    func webView(_ v: WKWebView, start task: WKURLSchemeTask) {
        let url = task.request.url!
        var body: Data?, type = "application/pdf"
        if url.scheme == "app-file" { body = samplePDF() } else {
            let file = ui.appendingPathComponent(url.path).standardizedFileURL
            if file.path.hasPrefix(ui.path + "/") { body = try? Data(contentsOf: file); type = Files.types[file.pathExtension] ?? "application/octet-stream" }
        }
        let head = ["Content-Type": type + (type.hasPrefix("text") ? "; charset=utf-8" : ""), "X-Content-Type-Options": "nosniff"]
        task.didReceive(HTTPURLResponse(url: url, statusCode: body == nil ? 404 : 200, httpVersion: nil, headerFields: head)!)
        task.didReceive(body ?? Data()); task.didFinish()
    }
    func webView(_ v: WKWebView, stop task: WKURLSchemeTask) {}
}

/// 最小宿主：按 bridge.md 的格式回话，数据只够显示一条消息。
final class Host: NSObject, WKScriptMessageHandlerWithReply {
    var calls: [String] = []
    func userContentController(_ c: WKUserContentController, didReceive m: WKScriptMessage) async -> (Any?, String?) {
        let body = m.body as? [String: Any] ?? [:]
        let method = body["method"] as? String ?? ""
        calls.append(method)
        let session: [String: Any] = ["id": "n1", "projectId": "p", "source": "pi", "title": "原生通道", "updatedAt": 1, "live": true, "state": "idle"]
        switch method {
        case "app.init": return (["ok": true, "result": ["version": "1", "sources": [["id": "pi", "name": "Pi"]], "tags": [["id": "none", "name": "未分组", "color": "#9aa3a4"]], "projects": [["id": "p", "tagId": "none", "name": "示例", "path": "/tmp/demo"]], "agents": [session], "prefs": [:], "capabilities": [:]]], nil)
        case "history.list": return (["ok": true, "result": ["items": [session], "total": 1]], nil)
        case "session.open": return (["ok": true, "result": ["session": session, "binding": "b", "seq": 0, "messages": [["id": "m", "role": "assistant", "state": "done", "blocks": [["id": "x", "type": "text", "md": "来自**宿主**的消息"]]]]]], nil)
        case "terminal.attach": return (["ok": true, "result": ["mode": "native"]], nil)
        case "files.list": return (["ok": false, "error": ["code": "denied", "message": "x"]], nil)
        default: return (["ok": true, "result": [:]], nil)
        }
    }
}

@MainActor final class Page {
    let view: WKWebView, window: NSWindow
    init(host: Host?) {
        let config = WKWebViewConfiguration()
        let files = Files()
        config.setURLSchemeHandler(files, forURLScheme: "app-ui")
        config.setURLSchemeHandler(files, forURLScheme: "app-file")
        let watch = "window.problems=[];addEventListener('securitypolicyviolation',e=>problems.push(e.violatedDirective+' '+e.blockedURI));addEventListener('error',e=>problems.push('error '+(e.message||e.target.src||e.target.href)),true);addEventListener('unhandledrejection',e=>problems.push('reject '+e.reason));"
        config.userContentController.addUserScript(WKUserScript(source: watch, injectionTime: .atDocumentStart, forMainFrameOnly: true))
        if let host { config.userContentController.addScriptMessageHandler(host, contentWorld: .page, name: "host") }
        view = WKWebView(frame: CGRect(x: 0, y: 0, width: 1440, height: 900), configuration: config)
        window = NSWindow(contentRect: view.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.contentView = view
        window.setFrameOrigin(NSPoint(x: -20000, y: -20000))
        window.orderBack(nil)
        if view.responds(to: NSSelectorFromString("_setWindowOcclusionDetectionEnabled:")) { view.setValue(false, forKey: "windowOcclusionDetectionEnabled") }
        view.load(URLRequest(url: URL(string: "app-ui://ui/index.html")!))
    }
    func js(_ code: String) async throws -> Any? { try await view.callAsyncJavaScript(code, arguments: [:], in: nil, contentWorld: .page) }
    func until(_ what: String, _ condition: String) async {
        for _ in 0..<80 {
            if (try? await js("return Boolean(\(condition))")) as? Bool == true { check(what, true); return }
            try? await Task.sleep(nanoseconds: 100_000_000)
        }
        check(what, false)
        print("    ", (try? await js("return JSON.stringify(window.problems)")) ?? "")
    }
    /// 左栏菜单、改名、命令面板、快捷键表和查找，各存一张图。
    func side(_ tone: String) async {
        let key = { (k: String, extra: String) in "dispatchEvent(new KeyboardEvent('keydown',{key:'\(k)',bubbles:true,cancelable:true\(extra)}))" }
        let close = "document.activeElement." + key("Escape", "")
        let menu = { (at: String) in "const n=document.querySelector('\(at)');const b=n.getBoundingClientRect();n.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:b.x+90,clientY:b.y+14}))" }
        for (at, name) in [("[data-key=t-work]", "分组菜单"), ("[data-key=p-seat]", "项目菜单"), ("#tree [data-key=s-s1]", "会话菜单"), ("#agents [data-key=a-s1]", "运行中菜单")] {
            _ = try? await js(menu(at))
            await until("\(tone)：\(name)", "!document.querySelector('#pop').hidden && document.querySelectorAll('#pop .row').length>3")
            await shot("系统 WebView：\(name)（\(tone)）")
            if name == "项目菜单" {
                _ = try? await js("document.querySelector('#pop [data-sub=color]').click()")
                await until("\(tone)：项目换分组", "!document.querySelector('#sub').hidden && document.querySelector('#sub [aria-checked=true]')")
                await shot("系统 WebView：项目换分组（\(tone)）")
                _ = try? await js(close)
            }
            _ = try? await js(close)
            await until("\(tone)：\(name)已关闭", "document.querySelector('#pop').hidden")
        }
        _ = try? await js(menu("[data-key=p-seat]"))
        _ = try? await js("[...document.querySelectorAll('#pop .row')].find(r=>r.textContent.includes('重命名')).click()")
        await until("\(tone)：就地改名", "document.activeElement.id==='rename'")
        await shot("系统 WebView：就地改名（\(tone)）")
        _ = try? await js(close)
        for (item, field, name) in [("add-new", "[name=parent]", "新建项目"), ("add-clone", "[name=url]", "从 Git 克隆"), ("add-tag", ".colors", "新建分组")] {
            _ = try? await js("document.querySelector('#addBtn').click()")
            if item == "add-new" { await shot("系统 WebView：添加菜单（\(tone)）") }
            _ = try? await js("document.querySelector('#pop [data-do=\(item)]').click()")
            await until("\(tone)：\(name)", "document.querySelector('#ask \(field)') && document.activeElement.name")
            await shot("系统 WebView：\(name)（\(tone)）")
            _ = try? await js("document.querySelector('#ask header button').click()")
            await until("\(tone)：\(name)已关闭", "!document.querySelector('#ask')")
        }
        _ = try? await js("for (const id of ['seat','shift']) document.querySelector(`[data-key=p-${id}]`).dispatchEvent(new MouseEvent('click',{bubbles:true,cancelable:true,metaKey:true}))")
        _ = try? await js("demo.lose('shift','offline')")
        await until("\(tone)：多选和打不开的文件夹", "document.querySelectorAll('#tree .proj.picked').length===2 && !document.querySelector('#pickBar').hidden && document.querySelector('#tree .lost')")
        await shot("系统 WebView：多选（\(tone)）")
        _ = try? await js("document.querySelector('[data-do=pick-clear]').click()")
        _ = try? await js("document.body." + key("p", ",metaKey:true,shiftKey:true"))
        await until("\(tone)：命令面板", "!document.querySelector('#pop').hidden && document.querySelector('#pop.wide .row')")
        await shot("系统 WebView：命令面板（\(tone)）")
        _ = try? await js(close)
        _ = try? await js("document.body." + key("/", ",metaKey:true"))
        await until("\(tone)：快捷键表", "document.querySelector('#ask.sheet')")
        await shot("系统 WebView：快捷键表（\(tone)）")
        _ = try? await js("document.querySelector('#ask header button').click()")
        _ = try? await js("document.body." + key("g", ",metaKey:true,shiftKey:true"))
        await until("\(tone)：改动列表", "document.querySelectorAll('.c-row').length>8")
        _ = try? await js("[...document.querySelectorAll('.c-row .go')].find(b=>b.textContent.includes('services.py')).click()")
        await until("\(tone)：差异的行号对齐", "document.querySelector('.diffs .no')?.textContent.split('\\n')[1].trim()==='28 28' && document.querySelector('.diffs .tx').children[1].className==='c'")
        await shot("系统 WebView：看改动（\(tone)）")
        _ = try? await js("(()=>{const d=document.querySelector('.diffs');d.focus();for(const k of ['ArrowDown','ArrowDown','ArrowDown','Enter'])d.dispatchEvent(new KeyboardEvent('keydown',{key:k,bubbles:true,cancelable:true}))})()")
        await until("\(tone)：写意见时代码区停在最左，意见框在可见区内", "(()=>{const d=document.querySelector('.diffs'),n=d.querySelector('.d-note.write'),v=d.getBoundingClientRect(),r=n?.getBoundingClientRect();return n&&n.contains(document.activeElement)&&d.scrollLeft===0&&r.left>=v.left&&r.right<=v.left+d.clientWidth})()")
        await shot("系统 WebView：写意见（\(tone)）")
        _ = try? await js("document.querySelector('.d-note [data-note=cancel]').click()")
        _ = try? await js("document.querySelector('[data-do=p-close]').click()")
        _ = try? await js("document.body." + key(",", ",metaKey:true"))
        await until("\(tone)：设置", "document.querySelector('#ask.settings [aria-selected=true]')")
        await shot("系统 WebView：设置（\(tone)）")
        _ = try? await js("document.querySelector('#ask [data-id=notify]').click()")
        await until("\(tone)：通知设置", "document.querySelectorAll('#ask .switch').length===4")
        await shot("系统 WebView：通知设置（\(tone)）")
        _ = try? await js("document.querySelector('#ask header button').click()")
        await until("\(tone)：设置已关闭", "!document.querySelector('#ask')")
        _ = try? await js("document.body." + key("f", ",metaKey:true"))
        _ = try? await js("const i=document.querySelector('#findText');i.value='座位';i.dispatchEvent(new Event('input',{bubbles:true}))")
        await until("\(tone)：查找并高亮", "CSS.highlights?.get('found-now')?.size")
        await shot("系统 WebView：查找（\(tone)）")
        _ = try? await js("document.querySelector('#findText')." + key("Escape", ""))
        await until("\(tone)：查找已关闭", "!document.querySelector('.find-bar')")
    }
    func shot(_ name: String) async {
        guard let shots, let image = try? await view.takeSnapshot(configuration: nil), let tiff = image.tiffRepresentation, let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) else { return }
        try? png.write(to: shots.appendingPathComponent(name + ".png"))
    }
}

var failed = 0
func check(_ what: String, _ ok: Bool) { print(ok ? "✓" : "✗", what); if !ok { failed += 1 } }

@MainActor func run() async {
    let page = Page(host: nil)
    await page.until("模块加载并显示会话", "document.querySelectorAll('#rows .msg').length")
    _ = try? await page.js("document.querySelector('[data-scene=files]').click()")
    await page.until("聊天里的图、公式和文件链接", "document.querySelectorAll('#log .diagram img').length===2 && document.querySelector('#log .katex') && document.querySelectorAll('#log .flink').length>=6")
    _ = try? await page.js("[...document.querySelectorAll('#log .flink')].find(a=>a.textContent.includes('预约流程.md')).click()")
    await page.until("Markdown 预览", "document.querySelector('#panel .diagram img')?.naturalWidth && document.querySelector('#panel .katex')")
    _ = try? await page.js("await document.fonts.ready")
    await page.until("公式字体已加载", "[...document.fonts].some(f=>/KaTeX/.test(f.family)&&f.status==='loaded')")
    await page.shot("系统 WebView：Markdown 预览")
    _ = try? await page.js("[...document.querySelectorAll('#log .flink')].find(a=>a.textContent==='PDF').click()")
    await page.until("PDF 框指向 app-file", "document.querySelector('iframe[src^=\"app-file:\"]')")
    try? await Task.sleep(nanoseconds: 1_200_000_000)
    await page.shot("系统 WebView：PDF")
    _ = try? await page.js("[...document.querySelectorAll('#log .flink')].find(a=>a.textContent==='网页版报告').click()")
    await page.until("网页预览没有脚本", "document.querySelector('iframe[sandbox]')?.contentDocument?.querySelector('h1') && !document.querySelector('iframe[sandbox]').contentDocument.querySelector('script') && window.pwned===undefined")
    // 窗口不在前台时 :focus-within 不成立，行里的按钮照样要进得去、还得回来。
    let press = "const press=k=>document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:k,bubbles:true,cancelable:true})),on=()=>document.activeElement.dataset.key,row=()=>document.querySelector('#tree .sess-row[data-id=s3]');"
    check("窗口不在前台", (try? await page.js("return !document.hasFocus()")) as? Bool == true)
    check("左栏按钮：不用时不排版", (try? await page.js("return !row().querySelector('.acts').getClientRects().length".replacingOccurrences(of: "row()", with: "document.querySelector('#tree .sess-row[data-id=s3]')"))) as? Bool == true)
    let into = (try? await page.js(press + "row().querySelector('.sess').focus();press('ArrowRight');const a=on();press('ArrowRight');const b=on();press('ArrowLeft');return [a,b,on()].join()")) as? String ?? "?"
    check("左栏按钮：→ 走到更多和归档，← 回来（\(into)）", into == "os-s3,sarchive-s3,s-s3")
    let redrawn = (try? await page.js(press + "press('ArrowRight');const {store}=await import('app-ui://ui/js/store.js');store.update({id:'s3',title:'后台重画'});await new Promise(r=>setTimeout(r,200));return [row().innerText.includes('后台重画'),on()].join()")) as? String ?? "?"
    check("左栏按钮：重画后焦点还在更多（\(redrawn)）", redrawn == "true,os-s3")
    let back = (try? await page.js(press + "document.activeElement.click();await new Promise(r=>setTimeout(r,100));const open=!document.querySelector('#pop').hidden;press('Escape');await new Promise(r=>setTimeout(r,100));return [open,document.querySelector('#pop').hidden,on()].join()")) as? String ?? "?"
    check("左栏按钮：Esc 关菜单后焦点回到更多（\(back)）", back == "true,true,os-s3")
    let left = (try? await page.js("document.querySelector('#newBtn').focus();return document.querySelector('#tree .sess-row[data-id=s3] .acts').getClientRects().length")) as? Int ?? -1
    check("左栏按钮：走开就收起", left == 0)
    _ = try? await page.js("demo.open('x1')")
    await page.until("恶意内容没有执行", "document.querySelector('#rows')?.textContent.includes('盖住页面') && window.pwned===undefined && !document.querySelector('#rows iframe,#rows form,#rows script')")
    let problems = (try? await page.js("return problems.join('\\n')")) as? String ?? "?"
    check("没有策略冲突和脚本错误", problems.isEmpty)
    if !problems.isEmpty { print("    ", problems) }

    _ = try? await page.js("document.querySelector('[data-scene=long]').click()")
    await page.until("5000 条会话打开", "document.querySelector('#rows')?.textContent.includes('批照片')")
    let timing = (try? await page.js("""
        const frame=()=>new Promise(r=>requestAnimationFrame(r)); const sc=document.querySelector('#scroll');
        for(let i=0;i<14;i++){sc.scrollTop=0;for(let k=0;k<8;k++)await frame();}
        const work=[];let empty=0;
        for(let i=0;i<240;i++){sc.scrollTop+=i<120?900:-900;await frame();const t=performance.now();const row=document.querySelector('#rows .msg');if(!row)empty++;row?.getBoundingClientRect();work.push(performance.now()-t);}
        const gaps=[];let last=performance.now();
        for(let i=0;i<120;i++){sc.scrollTop+=i<60?900:-900;await frame();const n=performance.now();gaps.push(n-last);last=n;}
        gaps.sort((a,b)=>a-b);return [document.querySelectorAll('#rows .msg').length,empty,gaps[60].toFixed(1),gaps[114].toFixed(1)].join(' ');
        """)) as? String ?? "失败"
    print("  滚动：同时存在条数、空白次数、帧间隔中位、95%（ms）=", timing)
    check("滚动没有空白", timing.split(separator: " ").count == 4 && timing.split(separator: " ")[1] == "0")

    _ = try? await page.js("demo.open('s4')")
    await page.until("历史图片：会话打开", "document.querySelector('#rows')?.textContent.includes('入座率')")
    _ = try? await page.js("demo.originals.fill('s4', 60)")
    await page.until("历史图片：看得见的自动显示", "document.querySelectorAll('#rows .shot.orig canvas').length>1")
    await page.shot("系统 WebView：历史图片")
    let pictures = (try? await page.js("""
        const frame=()=>new Promise(r=>requestAnimationFrame(r)); const sc=document.querySelector('#scroll');
        sc.dispatchEvent(new WheelEvent('wheel',{deltaY:-1})); const gaps=[];let last=performance.now();
        for(let i=0;i<300;i++){sc.scrollTop-=12;await frame();const n=performance.now();if(i>5)gaps.push(n-last);last=n;}
        gaps.sort((a,b)=>a-b);return [demo.log.filter(([k])=>k==='image').length,gaps[gaps.length>>1].toFixed(1),gaps[Math.floor(gaps.length*.95)].toFixed(1)].join(' ');
        """)) as? String ?? "失败"
    print("  边滚边取图：取图次数、帧间隔中位、95%（ms）=", pictures)
    await page.until("历史图片：停下后补上", "[...document.querySelectorAll('#rows .shot.orig')].filter(b=>{const r=b.getBoundingClientRect(),v=document.querySelector('#scroll').getBoundingClientRect();return r.top>v.top&&r.bottom<v.bottom}).every(b=>b.querySelector('canvas'))")
    _ = try? await page.js("document.querySelector('#rows .shot.orig canvas').parentNode.click()")
    await page.until("历史图片：点开看原图", "document.querySelector('#zoom .in > img')?.naturalWidth===1600")
    _ = try? await page.js("document.querySelector('#zoom [data-do=zoom-close]').click()")
    await page.until("历史图片：关掉就清空", "!document.querySelector('#zoom').open && !document.querySelector('#zoom').childElementCount")
    check("历史图片没有策略冲突和脚本错误", ((try? await page.js("return problems.join('\\n')")) as? String ?? "?").isEmpty)

    let chat = Page(host: nil)
    await chat.until("演示页就绪", "window.demo && document.querySelectorAll('#rows .msg').length")
    _ = try? await chat.js("document.querySelector('[data-scene=chat]').click()") // 页面会记住上次的会话，先切回来
    await chat.until("待确认卡片", "document.querySelector('.ask.live')")
    for dark in [false, true] {
        chat.window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        let tone = dark ? "深色" : "浅色"
        for (kind, name) in [("run", "确认命令"), ("edit", "确认改动"), ("choice", "选择题")] {
            _ = try? await chat.js("demo.ask('\(kind)')")
            try? await Task.sleep(nanoseconds: 500_000_000)
            await chat.shot("系统 WebView：\(name)（\(tone)）")
        }
        _ = try? await chat.js("document.querySelector('[data-do=ctl]').click()")
        await chat.until("\(tone)：选择器打开", "!document.querySelector('#pop').hidden && document.querySelector('#pop .row')")
        await chat.shot("系统 WebView：选择器（\(tone)）")
        _ = try? await chat.js("document.querySelector('[data-do=ctl]').click()")
        await chat.side(tone)
    }

    let host = Host()
    let native = Page(host: host)
    await native.until("原生通道：显示宿主给的消息", "document.querySelector('#rows strong')?.textContent==='宿主' && document.documentElement.dataset.host==='native'")
    _ = try? await native.js("window.hostReceive([{event:'session.patch',data:{sessionId:'n1',binding:'b',seq:1,ops:[{op:'upsert',message:{id:'m2',role:'assistant',state:'done',blocks:[{id:'y',type:'text',md:'推送来的消息'}]}}]}}])")
    await native.until("原生通道：收到推送", "document.querySelector('#rows').textContent.includes('推送来的消息')")
    _ = try? await native.js("document.querySelector('#bar [data-id=term]').click()")
    await native.until("原生终端：只留位置", "document.querySelector('#term.native') && !document.querySelector('#term').children.length")
    check("原生终端：上报了位置", host.calls.contains("terminal.update"))
    check("正式环境没有演示条", (try? await native.js("return !document.querySelector('.draft') && document.title==='牧云'")) as? Bool == true)
    print(failed == 0 ? "全部通过" : "\(failed) 项没有通过")
    exit(failed == 0 ? 0 : 1)
}

NSApplication.shared.setActivationPolicy(.prohibited)
Task { @MainActor in await run() }
NSApplication.shared.run()
