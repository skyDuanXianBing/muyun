// Separate, non-activating opaque window covering only the test window's frame.
import AppKit
let args = CommandLine.arguments.dropFirst().compactMap(Double.init)
guard args.count == 4, args[2] > 0, args[3] > 0 else { exit(2) }
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let frame = NSRect(x: args[0], y: args[1], width: args[2], height: args[3])
let cover = NSWindow(contentRect: frame, styleMask: .borderless, backing: .buffered, defer: false)
cover.backgroundColor = .windowBackgroundColor
cover.isOpaque = true
cover.hasShadow = false
cover.ignoresMouseEvents = true
cover.collectionBehavior = [.canJoinAllSpaces, .transient]
cover.orderFrontRegardless()
DispatchQueue.global().async {
    _ = readLine()
    DispatchQueue.main.async { app.terminate(nil) }
}
app.run()
