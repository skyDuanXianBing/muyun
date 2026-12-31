// 把一个方向的 SVG 生成各尺寸 PNG 和 Muyun.icns。只用系统自带的 WebKit 和 iconutil。
//   swift build-icon.swift <名字> <输出目录>        例：swift build-icon.swift cloud-dog /tmp/muyun
// 32 像素用 <名字>-small.svg，其余用 <名字>.svg。
import AppKit
import WebKit

func fail(_ message: String) -> Never {
  FileHandle.standardError.write(Data((message + "\n").utf8))
  exit(1)
}

guard CommandLine.arguments.count == 3 else { fail("用法：swift build-icon.swift <名字> <输出目录>") }
let name = CommandLine.arguments[1]
let source = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
let output = URL(fileURLWithPath: CommandLine.arguments[2])
let iconset = output.appendingPathComponent("Muyun.iconset")

func svg(_ file: String) -> String {
  guard let data = try? Data(contentsOf: source.appendingPathComponent(file)) else { fail("找不到 \(file)") }
  return data.base64EncodedString()
}
let full = svg("\(name).svg")
let small = svg("\(name)-small.svg")

// 每个尺寸都从矢量直接画，不用大图缩小。
let draw = """
const image = new Image();
image.src = 'data:image/svg+xml;base64,' + data;
await image.decode();
const canvas = document.createElement('canvas');
canvas.width = canvas.height = size;
canvas.getContext('2d').drawImage(image, 0, 0, size, size);
return canvas.toDataURL('image/png').split(',')[1];
"""

@MainActor func run() async throws {
  try FileManager.default.createDirectory(at: iconset, withIntermediateDirectories: true)
  let view = WKWebView(frame: NSRect(x: 0, y: 0, width: 64, height: 64))
  // 不放 1x 的 16 和 32 像素：实测 macOS 26 见到这两张会在外面再套一层灰底板。
  // 高分屏的 16 点用简化图；普通屏的 16、32 点由系统从完整图缩出来。
  let sizes = [(16, 2), (32, 2), (128, 1), (128, 2), (256, 1), (256, 2), (512, 1), (512, 2)]
  for (points, scale) in sizes {
    let size = points * scale
    let result = try await view.callAsyncJavaScript(
      draw, arguments: ["data": size <= 32 ? small : full, "size": size], contentWorld: .page)
    guard let text = result as? String, let png = Data(base64Encoded: text) else { fail("\(size) 像素没有画出来") }
    let file = "icon_\(points)x\(points)\(scale == 2 ? "@2x" : "").png"
    try png.write(to: iconset.appendingPathComponent(file))
  }
  let tool = Process()
  tool.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
  tool.arguments = ["-c", "icns", iconset.path, "-o", output.appendingPathComponent("Muyun.icns").path]
  try tool.run()
  tool.waitUntilExit()
  guard tool.terminationStatus == 0 else { fail("iconutil 失败") }
  print(output.appendingPathComponent("Muyun.icns").path)
}

_ = NSApplication.shared
Task { @MainActor in
  do { try await run() } catch { fail("生成失败：\(error)") }
  exit(0)
}
RunLoop.main.run()
