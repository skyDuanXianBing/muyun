//! Test executable only. One command at a time, no network listener or global input.
use super::*;
use block2::RcBlock;
use objc2::{
    runtime::{AnyObject, Sel},
    sel, ClassType,
};
use objc2_foundation::{NSError, NSString};
use objc2_web_kit::WKContentWorld;
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{symlink, FileTypeExt, MetadataExt},
    },
    path::Path,
    sync::{
        mpsc::{self, SyncSender},
        Mutex,
    },
    time::Duration,
};

static JOB: Mutex<Option<(Value, SyncSender<Value>)>> = Mutex::new(None);
fn deny() -> io::Error {
    io::Error::other("requires a separate, absolute test socket outside the user's Herdr config")
}
fn checked_socket(path: &Path) -> io::Result<PathBuf> {
    if !path.is_absolute() || env::args_os().len() != 1 {
        return Err(deny());
    }
    let target = path.canonicalize().map_err(|_| deny())?;
    let meta = target.metadata()?;
    // SAFETY: before starting threads, copy the account home from the passwd
    // entry immediately. An overridden HOME must not hide the real config.
    let account = unsafe {
        let uid = libc::geteuid();
        if !meta.file_type().is_socket() || meta.uid() != uid {
            return Err(deny());
        }
        let pw = libc::getpwuid(uid);
        if pw.is_null() || (*pw).pw_dir.is_null() {
            return Err(deny());
        }
        PathBuf::from(std::ffi::OsStr::from_bytes(
            std::ffi::CStr::from_ptr((*pw).pw_dir).to_bytes(),
        ))
    };
    let home = PathBuf::from(env::var_os("HOME").ok_or_else(deny)?);
    let mut forbidden = Vec::new();
    for dir in [account, home] {
        let config = dir.join(".config/herdr");
        if path.starts_with(&config) || config.canonicalize().is_ok_and(|p| target.starts_with(p)) {
            return Err(deny());
        }
        forbidden.push(config.join("herdr.sock"));
    }
    // Mirror the default socket resolution without running status (which
    // itself connects to the very service we must not contact).
    if let Some(root) = env::var_os("XDG_CONFIG_HOME") {
        forbidden.push(PathBuf::from(root).join("herdr/herdr.sock"))
    }
    if let Some(default) = env::var_os("HERDR_SOCKET_PATH") {
        forbidden.push(default.into())
    }
    if forbidden.iter().any(|p| {
        p.metadata()
            .is_ok_and(|m| (m.dev(), m.ino()) == (meta.dev(), meta.ino()))
    }) {
        return Err(deny());
    }
    Ok(target)
}

use objc2_app_kit::NSWindowOcclusionState;

type Occlusion = extern "C-unwind" fn(&NSWindow, Sel) -> NSWindowOcclusionState;
static ORIGINAL: OnceLock<Occlusion> = OnceLock::new();
extern "C-unwind" fn visible(w: &NSWindow, cmd: Sel) -> NSWindowOcclusionState {
    if w.contentView().is_some_and(|v| {
        v.subviews()
            .iter()
            .any(|c| c.downcast_ref::<WKWebView>().is_some())
    }) {
        NSWindowOcclusionState::Visible
    } else {
        ORIGINAL.get().expect("original occlusion method")(w, cmd)
    }
}
extern "C-unwind" fn inactive(_app: &NSApplication, _cmd: Sel) {}
extern "C-unwind" fn background(w: &NSWindow, _cmd: Sel, _sender: *mut AnyObject) {
    w.setCollectionBehavior(objc2_app_kit::NSWindowCollectionBehavior::CanJoinAllApplications);
    w.orderBack(None);
}
pub(super) fn passive_window(override_visibility: bool) -> crate::pty::Result<()> {
    // The shared production startup requests both key status and activation.
    // Only in this test executable: keep our background WK windows
    // rendering even when another app covers it. Other windows delegate
    // to AppKit. The replacement ABIs match each original selector.
    let activate = NSApplication::class()
        .instance_method(sel!(activate))
        .ok_or("activate unavailable")?;
    let front = NSWindow::class()
        .instance_method(sel!(makeKeyAndOrderFront:))
        .ok_or("window ordering unavailable")?;
    let state = NSWindow::class()
        .instance_method(sel!(occlusionState))
        .ok_or("occlusion unavailable")?;
    unsafe {
        let original =
            std::mem::transmute::<objc2::runtime::Imp, Occlusion>(state.implementation());
        ORIGINAL.set(original).map_err(|_| "already installed")?;
        if override_visibility {
            state.set_implementation(std::mem::transmute::<Occlusion, objc2::runtime::Imp>(
                visible,
            ));
        }
        activate.set_implementation(std::mem::transmute::<
            extern "C-unwind" fn(&NSApplication, Sel),
            objc2::runtime::Imp,
        >(inactive));
        front.set_implementation(std::mem::transmute::<
            extern "C-unwind" fn(&NSWindow, Sel, *mut AnyObject),
            objc2::runtime::Imp,
        >(background));
    }
    Ok(())
}
fn perf_command(window: &NSWindow, web: &WKWebView, p: &Value) -> Value {
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
    use objc2_foundation::{NSPoint, NSRange, NSSize};
    let Some(root) = window.contentView() else {
        return fail();
    };
    match p["op"].as_str() {
        Some("start") => crate::perf::start(),
        Some("finish") => return crate::perf::finish(),
        Some("ready") => return json!(crate::perf::ready()),
        Some("wheel") => {
            use objc2_core_graphics::{CGEvent, CGScrollEventUnit};
            let Some(px) = p["px"].as_i64().filter(|v| (-320..=320).contains(v)) else {
                return fail();
            };
            let Some(v) = root
                .subviews()
                .iter()
                .find(|v| v.downcast_ref::<WKWebView>().is_none() && !v.isHidden())
            else {
                return fail();
            };
            // Only call the isolated probe's own visible view. Never post a
            // global event or request permission to drive other applications.
            let Some(cg) = CGEvent::new_scroll_wheel_event2(
                None,
                CGScrollEventUnit::Pixel,
                1,
                px as i32,
                0,
                0,
            ) else {
                return fail();
            };
            let Some(event) = NSEvent::eventWithCGEvent(&cg) else {
                return fail();
            };
            if !event.hasPreciseScrollingDeltas() {
                return fail();
            }
            crate::perf::wheel(event.scrollingDeltaY());
            v.scrollWheel(&event);
            return json!([
                event.scrollingDeltaY(),
                v.bounds().size.width,
                v.bounds().size.height
            ]);
        }
        Some("echo" | "key") if crate::perf::ready() => {
            let Some(v) = root
                .subviews()
                .iter()
                .find(|v| v.downcast_ref::<WKWebView>().is_none() && !v.isHidden())
            else {
                return fail();
            };
            let text = NSString::from_str("x");
            if p["op"] == "key" {
                let Some(e)=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                    NSEventType::KeyDown,NSPoint::new(0.,0.),NSEventModifierFlags::empty(),0.,window.windowNumber(),None,&text,&text,false,7
                )else{return fail()};
                crate::perf::input();
                v.keyDown(&e);
                return json!(true);
            }
            let range = NSRange::new(isize::MAX as usize, 0);
            crate::perf::input();
            // SAFETY: this is the synthetic terminal's NSTextInputClient in
            // this process. Never inject system input or paste into another app.
            unsafe {
                let _: () =
                    objc2::msg_send![&*v,insertText:&*text as &AnyObject,replacementRange:range];
            }
        }
        Some("size") => {
            let (Some(w), Some(h)) = (p["w"].as_f64(), p["h"].as_f64()) else {
                return fail();
            };
            if !(760.0..=1650.0).contains(&w) || !(480.0..=960.0).contains(&h) {
                return fail();
            }
            window.setContentSize(NSSize::new(w, h));
        }
        Some("down" | "move" | "up") => {
            let (Some(x), Some(y), Some(t)) = (p["x"].as_f64(), p["y"].as_f64(), p["t"].as_f64())
            else {
                return fail();
            };
            let size = root.bounds().size;
            if !(0.0..size.width).contains(&x) || !(0.0..size.height).contains(&y) {
                return fail();
            }
            let kind = match p["op"].as_str() {
                Some("down") => NSEventType::LeftMouseDown,
                Some("move") => NSEventType::LeftMouseDragged,
                _ => NSEventType::LeftMouseUp,
            };
            let point = root.convertPoint_toView(NSPoint::new(x, size.height - y), None);
            let Some(event)=NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(kind,point,NSEventModifierFlags::empty(),t,window.windowNumber(),None,0,1,1.)else{return fail()};
            // The probe runs behind the active application. Deliver only to
            // this window's own WebView, never through the global event queue.
            if kind == NSEventType::LeftMouseDown
                && !root
                    .hitTest(NSPoint::new(x, size.height - y))
                    .is_some_and(|view| view.isDescendantOf(web))
            {
                return json!(false);
            }
            match kind {
                NSEventType::LeftMouseDown => web.mouseDown(&event),
                NSEventType::LeftMouseDragged => web.mouseDragged(&event),
                _ => web.mouseUp(&event),
            }
        }
        _ => return fail(),
    }
    json!(true)
}
fn fail() -> Value {
    json!({"error":"invalid command"})
}
// Exercise our own menu only, including a second command while AppKit is
// already inside terminate:. Never post a global event or activate the app.
fn quit_route(window: &NSWindow, route: &str) -> Option<()> {
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSModalPanelRunLoopMode};
    use objc2_foundation::{NSPoint, NSRunLoop, NSRunLoopCommonModes, NSTimer};
    let menu = NSApplication::sharedApplication(window.mtm()).mainMenu()?;
    if route == "menu" {
        let main = menu.itemAtIndex(0)?.submenu()?;
        let index = main.indexOfItemWithTitle(&NSString::from_str("退出"));
        if index < 0 {
            return None;
        }
        main.performActionForItemAtIndex(index);
        return Some(());
    }
    let q = NSString::from_str("q");
    let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,NSPoint::new(0.,0.),NSEventModifierFlags::Command,0.,window.windowNumber(),None,&q,&q,false,12
    )?;
    if route == "twice" {
        let (second, bar) = (event.clone(), menu.clone());
        let tick = RcBlock::new(move |_: std::ptr::NonNull<NSTimer>| {
            let _ = bar.performKeyEquivalent(&second);
        });
        // SAFETY: this example and the timer both run on the AppKit thread.
        unsafe {
            let t = NSTimer::timerWithTimeInterval_repeats_block(0.005, false, &tick);
            let run = NSRunLoop::mainRunLoop();
            run.addTimer_forMode(&t, NSRunLoopCommonModes);
            run.addTimer_forMode(&t, NSModalPanelRunLoopMode);
        }
    }
    menu.performKeyEquivalent(&event).then_some(())
}
extern "C" fn dispatch(_: *mut c_void) {
    if JOB.lock().expect("job").is_none() {
        return;
    }
    let target = JOB
        .lock()
        .expect("job")
        .as_ref()
        .and_then(|(job, _)| job["window"].as_i64());
    own_window(target, |window, web| {
        let Some((job, tx)) = JOB.lock().expect("job").take() else {
            return;
        };
        if let Some(params) = job.get("perf") {
            let _ = tx.send(perf_command(window, web, params));
        } else if let Some(route @ ("menu" | "key" | "twice")) = job["quitRoute"].as_str() {
            let _ = tx.send(json!(true));
            let _ = quit_route(window, route);
        } else if job["windows"] == true {
            let app = NSApplication::sharedApplication(window.mtm());
            let rows=app.windows().iter().filter(|w|w.isVisible()&&w.contentView().is_some_and(|v|v.subviews().iter().any(|c|c.downcast_ref::<WKWebView>().is_some()))).map(|w|json!({"id":w.windowNumber(),"level":w.level(),"x":w.frame().origin.x,"y":w.frame().origin.y,"width":w.frame().size.width,"height":w.frame().size.height})).collect::<Vec<_>>();
            let _ = tx.send(json!(rows));
        } else if job["closeWindow"] == true {
            window.performClose(None);
            let _ = tx.send(json!(true));
        } else if job["moveWindow"] == true {
            window.setContentSize(objc2_foundation::NSSize::new(841., 573.));
            window.setFrameOrigin(objc2_foundation::NSPoint::new(74., 93.));
            let _ = tx.send(json!(true));
        } else if let Some(expr) = job["js"].as_str() {
            let answer = RcBlock::new(move |value: *mut AnyObject, err: *mut NSError| {
                // SAFETY: WebKit retains the result throughout this callback.
                let result = unsafe { value.as_ref() }
                    .filter(|_| err.is_null())
                    .and_then(|o| o.downcast_ref::<NSString>())
                    .and_then(|s| serde_json::from_str::<Value>(&s.to_string()).ok())
                    .unwrap_or_else(|| json!({"error":"javascript failed"}));
                let _ = tx.send(result);
            });
            let body = NSString::from_str(&format!(
                "return JSON.stringify((await (\n{expr}\n)) ?? null)"
            ));
            unsafe {
                web.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                    &body,
                    None,
                    None,
                    &WKContentWorld::pageWorld(web.mtm()),
                    Some(&answer),
                )
            };
        } else if let Some(name) = job["shot"].as_str() {
            let path = PathBuf::from(name);
            if !path.is_absolute()
                || path.extension().is_none_or(|e| e != "png")
                || name.contains('\0')
                || path.exists()
            {
                let _ = tx.send(json!({"ok":false,"error":"invalid or existing PNG path"}));
                return;
            }
            let answer = RcBlock::new(move |value: *mut AnyObject, err: *mut NSError| {
                // SAFETY: WebKit owns the callback value until this returns.
                let shown = unsafe { value.as_ref() }
                    .filter(|_| err.is_null())
                    .and_then(|v| v.downcast_ref::<NSString>())
                    .is_some_and(|s| s.to_string() == "visible");
                let mut result = json!({"ok":false,"error":"WebKit hidden or page not ready"});
                if shown {
                    own_window(target, |w, _| {
                        result = if live::capture_to(w, &path) {
                            json!({"ok":true})
                        } else {
                            json!({"ok":false,"error":"window capture blank, unavailable or unwritable"})
                        };
                    });
                }
                let _ = tx.send(result);
            });
            let body=NSString::from_str("if(document.visibilityState !== 'visible' || !document.querySelector('#body'))return 'hidden'; return await Promise.race([new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(()=>r(document.visibilityState)))),new Promise(r=>setTimeout(()=>r('hidden'),1500))])");
            unsafe {
                web.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                    &body,
                    None,
                    None,
                    &WKContentWorld::pageWorld(web.mtm()),
                    Some(&answer),
                )
            };
        } else {
            let _ = tx.send(fail());
        }
    });
    if JOB.lock().expect("job").is_some() {
        later(25, dispatch)
    }
}
fn serve(config: tempfile::TempDir) {
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        let job: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        let single = job.as_object().is_some_and(|m| m.len() == 1);
        let quit = single && job["quit"] == true;
        let reply = if quit {
            json!({"ok":true})
        } else if single && job["testConfig"] == true {
            // Only the isolated probe's own temporary alias. A test TUI must
            // hash the identical client socket path to share color settings.
            json!({"path":env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)})
        } else if single
            || (job["window"].is_i64() && job.as_object().is_some_and(|m| m.len() == 2))
        {
            let (tx, rx) = mpsc::sync_channel(1);
            *JOB.lock().expect("job") = Some((job, tx));
            later(0, dispatch);
            match rx.recv_timeout(Duration::from_secs(60)) {
                Ok(v) => v,
                Err(_) => {
                    let _ = writeln!(out, "{{\"error\":\"timeout\"}}");
                    break;
                }
            }
        } else {
            fail()
        };
        if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() || quit {
            break;
        }
    }
    drop(config);
    extern "C" fn quit_all(_: *mut c_void) {
        NSApplication::sharedApplication(MainThreadMarker::new().expect("main")).terminate(None);
    }
    later(0, quit_all);
}
pub(super) fn run(socket: PathBuf) -> crate::pty::Result<()> {
    // Cold-launch tests use a fresh, private probe directory rather than
    // aliasing an existing server socket. It must never resolve to real HOME.
    let cold = socket == Path::new("isolated-first-run");
    if cold {
        let home = PathBuf::from(env::var_os("HOME").ok_or_else(deny)?);
        if home.parent() != Some(Path::new("/private/tmp"))
            || !home
                .file_name()
                .is_some_and(|s| s.as_encoded_bytes().starts_with(b"myfirst-"))
            || home.canonicalize()? != home
            || !home.join(".desktop-test-only").is_file()
            || env::args_os().len() != 1
        {
            return Err(deny().into());
        }
    }
    let socket = if cold {
        None
    } else {
        Some(checked_socket(&socket)?)
    };
    let exe = env::current_exe()?;
    if !exe.with_file_name("herdr").is_file()
        || !exe
            .parent()
            .and_then(Path::parent)
            .is_some_and(|dir| dir.join("Resources/ui/index.html").is_file())
    {
        return Err("stage beside the bundled CLI and Resources/ui".into());
    }
    let config = tempfile::Builder::new()
        .prefix("my-probe-")
        .tempdir_in("/private/tmp")?;
    let root = config.path().join(if cfg!(debug_assertions) {
        "herdr-dev"
    } else {
        "herdr"
    });
    std::fs::create_dir(&root)?;
    if let Some(socket) = socket {
        // The desktop only calls a server ready once both of its endpoints answer.
        let client = socket.with_file_name("herdr-client.sock");
        if client.exists() {
            symlink(checked_socket(&client)?, root.join("herdr-client.sock"))?;
        }
        symlink(socket, root.join("herdr.sock"))?;
    }
    // Both Launch::helper and the desktop submitter intentionally discard
    // inherited socket overrides. Route them through the same private config.
    if cold {
        let home = PathBuf::from(env::var_os("HOME").ok_or_else(deny)?);
        for name in ["config", "state"] {
            let dir = home.join(name);
            std::fs::create_dir_all(&dir)?;
            if dir.canonicalize()? != dir {
                return Err(deny().into());
            }
        }
        env::set_var("XDG_CONFIG_HOME", home.join("config"));
        env::set_var("XDG_STATE_HOME", home.join("state"));
    } else {
        env::set_var("XDG_CONFIG_HOME", config.path());
    }
    env::remove_var("MUYUN_PROBE_SOCKET");
    env::remove_var("DESKTOP_PROBE_RUNTIME");
    env::remove_var("HERDR_SOCKET_PATH");
    env::remove_var("HERDR_CLIENT_SOCKET_PATH");
    passive_window(true)?;
    std::thread::spawn(move || serve(config));
    crate::platform::run()
}
