// 在系统 WebView 里量每帧耗时，解除 60 帧偏好，跟随屏幕刷新率。
// 用法：swift tests/fps.swift <ui 目录> [场景,场景 | cpu] [cap]     测的时候会在屏幕上开一个窗口，不抢焦点
// cpu 只量静止时网页进程的占用；cap 保留系统默认的 60 帧偏好，用来对比。
import AppKit
import WebKit

let ui = URL(fileURLWithPath: CommandLine.arguments[1]).standardizedFileURL
let pick = CommandLine.arguments.count > 2 ? CommandLine.arguments[2] : ""

final class Files: NSObject, WKURLSchemeHandler {
    static let types = ["html": "text/html", "js": "text/javascript", "css": "text/css", "woff2": "font/woff2"]
    func webView(_ v: WKWebView, start task: WKURLSchemeTask) {
        let url = task.request.url!, file = ui.appendingPathComponent(url.path).standardizedFileURL
        let body = file.path.hasPrefix(ui.path + "/") ? try? Data(contentsOf: file) : nil
        let type = Files.types[file.pathExtension] ?? "application/octet-stream"
        task.didReceive(HTTPURLResponse(url: url, statusCode: body == nil ? 404 : 200, httpVersion: nil, headerFields: ["Content-Type": type + (type.hasPrefix("text") ? "; charset=utf-8" : "")])!)
        task.didReceive(body ?? Data()); task.didFinish()
    }
    func webView(_ v: WKWebView, stop task: WKURLSchemeTask) {}
}

/// 网页内容进程和绘制进程至今用掉的 CPU 秒数。
@MainActor func cpuSeconds(_ view: WKWebView) -> Double {
    ["_webProcessIdentifier", "_gpuProcessIdentifier"].reduce(0) { sum, key in
        guard view.responds(to: NSSelectorFromString(key)), let pid = view.value(forKey: key) as? Int32 else { return sum }
        var info = rusage_info_v4()
        let ok = withUnsafeMutablePointer(to: &info) { $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V4, $0) } }
        var base = mach_timebase_info_data_t(); mach_timebase_info(&base)
        return ok == 0 ? sum + Double(info.ri_user_time + info.ri_system_time) * Double(base.numer) / Double(base.denom) / 1e9 : sum
    }
}

/// 系统未公开的偏好，只在测量里用；没有就保持系统默认。
func uncap(_ preferences: WKPreferences) -> Bool {
    let list = NSSelectorFromString("_features"), set = NSSelectorFromString("_setEnabled:forFeature:")
    guard (WKPreferences.self as AnyObject).responds(to: list), preferences.responds(to: set),
          let features = (WKPreferences.self as AnyObject).perform(list)?.takeUnretainedValue() as? [NSObject],
          let feature = features.first(where: { ($0.value(forKey: "key") as? String)?.contains("60FPS") == true }) else { return false }
    typealias Call = @convention(c) (AnyObject, Selector, Bool, AnyObject) -> Void
    unsafeBitCast(preferences.method(for: set), to: Call.self)(preferences, set, false, feature)
    return true
}

@MainActor func run() async {
    let config = WKWebViewConfiguration(), files = Files()
    config.setURLSchemeHandler(files, forURLScheme: "app-ui")
    let capped = CommandLine.arguments.contains("cap")
    let free = !capped && uncap(config.preferences)
    let screen = NSScreen.main!
    let window = NSWindow(contentRect: NSRect(x: screen.visibleFrame.minX, y: screen.visibleFrame.minY, width: min(1440, screen.visibleFrame.width), height: min(900, screen.visibleFrame.height)), styleMask: [.borderless], backing: .buffered, defer: false)
    let view = WKWebView(frame: window.contentView!.bounds, configuration: config)
    window.contentView = view
    window.ignoresMouseEvents = true
    window.orderFrontRegardless()
    if view.responds(to: NSSelectorFromString("_setWindowOcclusionDetectionEnabled:")) { view.setValue(false, forKey: "windowOcclusionDetectionEnabled") }
    view.load(URLRequest(url: URL(string: "app-ui://ui/index.html")!))
    let js = { (code: String) async throws -> Any? in try await view.callAsyncJavaScript(code, arguments: [:], in: nil, contentWorld: .page) }
    for _ in 0..<100 { if (try? await js("return Boolean(window.demo && document.querySelectorAll('#rows .msg').length)")) as? Bool == true { break }; try? await Task.sleep(nanoseconds: 100_000_000) }
    var load = [0.0, 0.0, 0.0]; getloadavg(&load, 3)
    print("屏幕 \(screen.maximumFramesPerSecond) Hz，解除 60 帧偏好：\(free ? "是" : capped ? "否" : "没有这个偏好")，负载 \(String(format: "%.1f", load[0]))")
    if pick == "cpu" {
        for (name, code) in [("静止", "demo.open('s3')"), ("一个会话在运行", "demo.open('s2')")] {
            _ = try? await js(code)
            try? await Task.sleep(nanoseconds: 3_000_000_000)
            let from = cpuSeconds(view), start = Date()
            try? await Task.sleep(nanoseconds: 8_000_000_000)
            print("\(name)：CPU \(String(format: "%.1f", (cpuSeconds(view) - from) / Date().timeIntervalSince(start) * 100))%")
        }
        exit(0)
    }
    do {
        _ = try await js(String(contentsOf: ui.appendingPathComponent("tests/fps.js"), encoding: .utf8))
        let text = try await js("""
            const list='\(pick)'.split(',').filter(Boolean);const out=await measureFps(list.length?list:null);const f=(n)=>n.toFixed(1).padStart(6);
            return Object.entries(out).map(([k,v])=>v.error?k+'：'+v.error:k.padEnd(6,'　')+' 帧间隔 中位'+f(v.mid)+' 95%'+f(v.slow)+'｜每帧工作 中位'+f(v.work)+' 95%'+f(v.work95)+' 最长'+f(v.max)+(v.open?'｜展开'+f(v.open):'')).join('\\n')
            """)
        print(text as? String ?? "没有结果")
    } catch { print("失败：", error) }
    exit(0)
}
NSApplication.shared.setActivationPolicy(.accessory)
Task { @MainActor in await run() }
NSApplication.shared.run()
