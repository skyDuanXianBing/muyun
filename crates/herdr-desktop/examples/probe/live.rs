//! Fixed test commands only. No keyboard delivery outside the test window.
use super::*;
use std::{
    io::BufRead,
    sync::atomic::{AtomicU8, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
static ACTION: AtomicU8 = AtomicU8::new(0);
pub(super) fn start() {
    std::thread::spawn(|| {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let Some(&command) = line.as_bytes().first() else {
                continue;
            };
            ACTION.store(command, Ordering::Release);
            later(0, step)
        }
        later(0, close)
    });
}
// WindowServer composition (including the WK process and sibling views).
// Always use our own NSWindow's positive ID with optionIncludingWindow. Never
// fall back to all windows, the screen, or an NSView backing-store bitmap.
fn capture(w: &NSWindow) -> bool {
    std::env::var_os("HOME")
        .is_some_and(|home| capture_to(w, &PathBuf::from(home).join("window.png")))
}
pub(super) fn capture_to(w: &NSWindow, output: &std::path::Path) -> bool {
    use objc2::AnyThread;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep};
    use objc2_core_foundation::CFRetained;
    use objc2_core_graphics::CGImage;
    use objc2_foundation::{NSDictionary, NSRect, NSString};
    extern "C" {
        static CGRectNull: NSRect;
        fn CGWindowListCreateImage(
            rect: NSRect,
            options: u32,
            window: u32,
            image_options: u32,
        ) -> *mut CGImage;
    }
    let Ok(id) = u32::try_from(w.windowNumber()) else {
        return false;
    };
    if id == 0 {
        return false;
    }
    unsafe {
        let Some(raw) = std::ptr::NonNull::new(CGWindowListCreateImage(CGRectNull, 1 << 3, id, 1))
        else {
            return false;
        };
        let image = CFRetained::from_raw(raw);
        let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &image);
        if std::env::var_os("DESKTOP_PROBE_RUNTIME").is_none() && !has_content(&rep) {
            return false;
        }
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
            .is_some_and(|png| {
                png.writeToFile_atomically(&NSString::from_str(&output.to_string_lossy()), true)
            })
    }
}
// Ignore traffic lights, window chrome and rounded corners: even a blank
// white WebKit surface has contrast there. Require interior glyphs instead.
fn has_content(rep: &objc2_app_kit::NSBitmapImageRep) -> bool {
    let (width, height, stride) = (rep.pixelsWide(), rep.pixelsHigh(), rep.bytesPerRow());
    let ptr = rep.bitmapData();
    if width < 700
        || height < 440
        || ptr.is_null()
        || rep.isPlanar()
        || rep.bitsPerSample() != 8
        || rep.bitsPerPixel() != 32
        || stride < width * 4
    {
        return false;
    }
    let mut edges = 0;
    for y in (height / 7..height * 9 / 10).step_by(3) {
        // SAFETY: the retained, non-planar bitmap owns height rows, each
        // with at least width * 4 bytes; read one row during this call only.
        let row = unsafe { std::slice::from_raw_parts(ptr.offset(y * stride), width as usize * 4) };
        for x in (width as usize / 20..width as usize * 19 / 20).step_by(3) {
            let i = x * 4;
            if row[i + 1].abs_diff(row[i + 13]) > 28 {
                edges += 1;
                if edges >= 24 {
                    return true;
                }
            }
        }
    }
    false
}
fn ack(s: &str) {
    ACTION.store(0, Ordering::Release);
    println!("{s}")
}
extern "C" fn step(_: *mut c_void) {
    let command = ACTION.load(Ordering::Acquire);
    if command == 0 {
        return;
    }
    own(|w, web| {
        let Some(root) = w.contentView() else { return };
        let canvas = root
            .subviews()
            .iter()
            .find(|v| v.downcast_ref::<WKWebView>().is_none() && !v.isHidden());
        match command {
            b'a' if canvas.is_some() => ack("attached"),
            b'a' => js(
                web,
                r#"if (!document.querySelector('[data-id="term"]'))document.querySelector('.agent')?.click();
                else if(document.querySelector('#composer') && !document.querySelector('#term'))document.querySelector('[data-do="view"][data-id="term"]').click()"#,
            ),
            b'd' if canvas.is_none() => ack("detached"),
            b'd' => js(
                web,
                r#"document.querySelector('[data-do="view"][data-id="chat"]')?.click()"#,
            ),
            b'i' => {
                let Some(v) = canvas else {
                    return ack("hidden");
                };
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .expect("clock")
                    .as_nanos();
                let text = objc2_foundation::NSString::from_str("x");
                let range = objc2_foundation::NSRange::new(isize::MAX as usize, 0);
                unsafe {
                    let _: () = objc2::msg_send![&*v,insertText:&*text as &objc2::runtime::AnyObject,replacementRange:range];
                }
                ack(&now.to_string())
            }
            b'0' | b'1' => {
                if command == b'0' {
                    static DIAGNOSTIC: OnceLock<Instant> = OnceLock::new();
                    if DIAGNOSTIC.get_or_init(Instant::now).elapsed().as_secs() > 8 {
                        if w.isKeyWindow() {
                            ack("still live while frontmost")
                        } else {
                            ack("still live while inactive")
                        }
                        return;
                    }
                }
                let expected = if command == b'0' {
                    "no-agents"
                } else {
                    "has-agents"
                };
                if unsafe { web.title() }.is_some_and(|s| s.to_string() == expected) {
                    ack(expected)
                } else {
                    js(
                        web,
                        r#"if(document.documentElement.dataset.host==='native')document.title=document.querySelector('.agent')?'has-agents':'no-agents'"#,
                    )
                }
            }
            b'b' => {
                let Some(v) = canvas else {
                    return ack("hidden");
                };
                let size = root.bounds().size;
                let web_hit = |x, y| {
                    root.hitTest(objc2_foundation::NSPoint::new(x, size.height - y))
                        .is_some_and(|target| target.isDescendantOf(web))
                };
                if !web_hit(100., 90.) || !web_hit(360., 25.) || !v.clipsToBounds() {
                    return ack("obscured");
                }
                let frame = v.frame();
                ack(&format!(
                    "{:.0} {:.0} {:.0} {:.0} {:.0}",
                    size.width,
                    size.height,
                    frame.origin.x,
                    size.height - frame.origin.y - frame.size.height,
                    frame.size.width
                ))
            }
            b'z' => {
                use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
                let plus = objc2_foundation::NSString::from_str("+");
                if let (Some(v),Some(e))=(canvas,NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(NSEventType::KeyDown,objc2_foundation::NSPoint::new(0.,0.),NSEventModifierFlags::Command,0.,w.windowNumber(),None,&plus,&plus,false,24)){
                    let before=v.bounds().size;
                    v.keyDown(&e);
                    ack(if v.bounds().size.width<before.width{"zoomed"}else{"not-zoomed"})
                }
            }
            b'w' => {
                w.setContentSize(objc2_foundation::NSSize::new(1420., 740.));
                ack("resized")
            }
            b'p' => {
                js(web, "document.querySelector('#panelToggle').click()");
                ack("panel")
            }
            b'g' => {
                js(web,"for(let i=0;i<5;i++)document.querySelector('#grip').dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowRight',bubbles:true}))");
                ack("grip")
            }
            b'h' | b'v' => {
                let visible = command == b'v';
                if visible == canvas.is_some() {
                    ack(if visible { "visible" } else { "hidden" })
                } else if visible {
                    js(web,"webkit.messageHandlers.host.postMessage({method:'terminal.update',params:{visible:true}})")
                } else {
                    js(web,"webkit.messageHandlers.host.postMessage({method:'terminal.update',params:{visible:false}})")
                }
            }
            b't' => {
                w.toggleFullScreen(None);
                ack("toggled")
            }
            b'r' => {
                root.setNeedsDisplay(true);
                root.display();
                ack("redrawn")
            }
            b'c' => ack(if capture(w) {
                "captured"
            } else {
                "not-captured"
            }),
            b'f' => {
                w.setCollectionBehavior(
                    objc2_app_kit::NSWindowCollectionBehavior::CanJoinAllApplications,
                );
                w.orderFrontRegardless();
                w.makeKeyAndOrderFront(None);
                ack("front")
            }
            b'l' | b'n' => {
                js(
                    web,
                    if command == b'l' {
                        r#"import('./js/theme.js').then(t=>t.setTheme('light'))"#
                    } else {
                        r#"import('./js/theme.js').then(t=>t.setTheme('dark'))"#
                    },
                );
                ack("theme")
            }
            b'm' => {
                w.setContentSize(objc2_foundation::NSSize::new(1460., 900.));
                w.center();
                ack("large")
            }
            b'k' => {
                if canvas.is_none() {
                    if unsafe { web.title() }.is_some_and(|s| s.to_string() == "chat-ready") {
                        ack("chat-ready")
                    } else {
                        js(
                            web,
                            r#"if(!document.querySelector('[data-id="term"]'))document.querySelector('.agent')?.click();
                      if(document.querySelector('#composer'))document.title='chat-ready'"#,
                        )
                    }
                }
            }
            b'A'..=b'Z' => {
                let title = unsafe { web.title() }
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                if let Some(status) = title.strip_prefix(&format!("check:{}:", command as char)) {
                    js(web, "document.title=''");
                    ack(status)
                } else {
                    js(
                        web,
                        &format!("({})('{}')", include_str!("send.js"), command as char),
                    )
                }
            }
            b'j' => {
                w.performMiniaturize(None);
                ack("minimizing")
            }
            b'u' => {
                if w.isMiniaturized() {
                    w.deminiaturize(None)
                }
                ack("revealing")
            }
            b'o' => {
                w.orderOut(None);
                ack("ordered-out")
            }
            b'e' => {
                let frame = w.frame();
                ack(&format!(
                    "{} {} {} {}",
                    frame.origin.x, frame.origin.y, frame.size.width, frame.size.height
                ))
            }
            b'y' => ack(if w.isMiniaturized() {
                "mini"
            } else if w
                .occlusionState()
                .contains(objc2_app_kit::NSWindowOcclusionState::Visible)
            {
                "visible"
            } else {
                "occluded"
            }),
            b'q' => w.performClose(None),
            _ => ack("unknown"),
        }
    });
    if ACTION.load(Ordering::Acquire) != 0 {
        later(50, step)
    }
}
