//! Opt-in smoke driver. Only the controlled, bundled test page can report success.
#[cfg(target_os = "macos")]
#[path = "perf/native.rs"]
mod perf;
#[cfg(target_os = "macos")]
macro_rules! probe_frame {
    (span $name:literal)=>{let _sample=crate::perf::span($name);};
    ($f:ident($($arg:expr),*))=>{crate::perf::$f($($arg),*)};
}
#[cfg(target_os = "macos")]
#[path = "../src/platform/mod.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "../src/pty.rs"]
mod pty;
#[cfg(target_os = "macos")]
#[path = "../src/vt.rs"]
mod vt;
#[cfg(target_os = "macos")]
mod probe {
    mod control;
    mod live;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSApplication, NSWindow};
    use objc2_web_kit::WKWebView;
    use std::{env, ffi::c_void, path::PathBuf, sync::OnceLock, time::Instant};
    static START: OnceLock<Instant> = OnceLock::new();
    extern "C" {
        static _dispatch_main_q: c_void;
        fn dispatch_time(when: u64, delta: i64) -> u64;
        fn dispatch_after_f(
            when: u64,
            q: *const c_void,
            context: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
    }
    fn later(ms: i64, callback: extern "C" fn(*mut c_void)) {
        unsafe {
            dispatch_after_f(
                dispatch_time(0, ms * 1_000_000),
                &raw const _dispatch_main_q,
                std::ptr::null_mut(),
                callback,
            )
        }
    }
    fn own(f: impl FnOnce(&NSWindow, &WKWebView)) {
        own_window(None, f)
    }
    fn own_window(target: Option<i64>, f: impl FnOnce(&NSWindow, &WKWebView)) {
        let app = NSApplication::sharedApplication(MainThreadMarker::new().expect("main"));
        for w in app.windows() {
            if target.is_some_and(|id| id != w.windowNumber() as i64) {
                continue;
            }
            if let Some(v) = w.contentView() {
                for child in v.subviews() {
                    if let Some(web) = child.downcast_ref::<WKWebView>() {
                        return f(&w, web);
                    }
                }
            }
        }
    }
    fn js(web: &WKWebView, source: &str) {
        unsafe {
            web.evaluateJavaScript_completionHandler(
                &objc2_foundation::NSString::from_str(source),
                None,
            )
        }
    }
    fn exercise(w: &NSWindow, web: &WKWebView) {
        use objc2::{msg_send, runtime::AnyObject};
        use objc2_foundation::{NSRange, NSString};
        let Some(root) = w.contentView() else { return };
        let Some(v) = root
            .subviews()
            .iter()
            .find(|v| v.downcast_ref::<WKWebView>().is_none() && !v.isHidden())
        else {
            return;
        };
        static SENT: OnceLock<()> = OnceLock::new();
        SENT.get_or_init(||{
            assert!(v.frame().size.width>80.&&v.frame().size.height>40.);
            use objc2_app_kit::{NSEvent,NSEventType,NSEventModifierFlags};
            assert!(w.firstResponder().is_some_and(|f|std::ptr::eq::<AnyObject>(f.as_ref() as &AnyObject,v.as_ref() as &AnyObject)));
            let width=v.bounds().size.width;
            let plus=NSString::from_str("+");
            let zoom=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(NSEventType::KeyDown,objc2_foundation::NSPoint::new(0.,0.),NSEventModifierFlags::Command,0.,w.windowNumber(),None,&plus,&plus,false,24).expect("zoom");
            assert!(v.performKeyEquivalent(&zoom));
            assert!(v.bounds().size.width < width);
            let none=NSRange::new(isize::MAX as usize,0);
            unsafe{
                let _:()=msg_send![&*v,setMarkedText:&*NSString::from_str("zhong") as &AnyObject,selectedRange:NSRange::new(5,0),replacementRange:none];
                let _:()=msg_send![&*v,insertText:&*NSString::from_str("中文😀") as &AnyObject,replacementRange:none];
            }
            w.setContentSize(objc2_foundation::NSSize::new(1017.,646.));
            js(web,r#"document.title="covering";webkit.messageHandlers.host.postMessage({method:"terminal.update",params:{visible:false}}).then(()=>document.title="hidden")"#);
        });
    }
    extern "C" fn close(_: *mut c_void) {
        own(|w, _| w.performClose(None))
    }
    extern "C" fn sample(_: *mut c_void) {
        let elapsed = START.get().expect("timer").elapsed().as_millis();
        if elapsed > 12000 {
            std::process::exit(1)
        }
        let mut ready = false;
        own(|_, web| {
            ready = unsafe { web.title() }.is_some_and(|v| v.to_string() == "sample-ready");
            if !ready {
                js(
                    web,
                    r#"if(document.documentElement.dataset.host==='native' && document.querySelector('.start, #main [data-id="term"]')) document.title="sample-ready""#,
                )
            }
        });
        if ready {
            println!("ready_ms={elapsed}");
            later(8500, close)
        } else {
            later(10, sample)
        }
    }
    extern "C" fn reader(_: *mut c_void) {
        let elapsed = START.get().expect("timer").elapsed().as_millis();
        if elapsed > 18000 {
            eprintln!("reader timeout");
            std::process::exit(1)
        }
        later(10, reader);
        own(
            |w, web| match unsafe { web.title() }.map(|s| s.to_string()).as_deref() {
                Some("reader-ok") => {
                    println!("reader=ok");
                    w.performClose(None)
                }
                Some("reader-failed") => {
                    eprintln!("reader failed");
                    std::process::exit(1)
                }
                Some("tree") => {
                    static TREE: OnceLock<()> = OnceLock::new();
                    TREE.get_or_init(|| println!("tree_dom_ms={elapsed}"));
                    js(
                        web,
                        r#"if (!document.querySelector('[data-id="term"]'))document.querySelector('.agent')?.click();if(document.body.innerText.includes('synthetic-initial'))document.title='reader-start'"#,
                    )
                }
                Some("reader-start") => {
                    static READING: OnceLock<()> = OnceLock::new();
                    READING.get_or_init(|| println!("reader_ready_ms={elapsed}"));
                    js(
                        web,
                        r#"if(document.body.innerText.includes('synthetic-append'))document.title='reader-patch'"#,
                    )
                }
                Some("reader-patch") => js(web, include_str!("../packaging/probe/reader.js")),
                Some("reader-check") => (),
                _ => js(
                    web,
                    r#"if(document.documentElement.dataset.host==='native' && document.querySelector('.proj'))document.title='tree'"#,
                ),
            },
        )
    }
    extern "C" fn poll(_: *mut c_void) {
        let elapsed = START.get().expect("timer").elapsed().as_millis();
        if elapsed > 12000 {
            eprintln!("probe timeout");
            std::process::exit(1)
        }
        later(10, poll);
        own(
            |w, web| match unsafe { web.title() }.map(|s| s.to_string()).as_deref() {
                Some("hidden") => {
                    let root = w.contentView().expect("root");
                    assert!(root
                        .subviews()
                        .iter()
                        .all(|v| v.isHidden() || v.downcast_ref::<WKWebView>().is_some()));
                    js(
                        web,
                        r#"document.title="showing";webkit.messageHandlers.host.postMessage({method:"terminal.update",params:{visible:true}}).then(()=>document.title="shown")"#,
                    )
                }
                Some("shown") => {
                    let root = w.contentView().expect("root");
                    assert!(root
                        .subviews()
                        .iter()
                        .any(|v| !v.isHidden() && v.downcast_ref::<WKWebView>().is_none()));
                    js(
                        web,
                        r#"document.title="attached";document.querySelector('[data-do="view"][data-id="chat"]').click()"#,
                    )
                }
                Some("covering" | "showing") => (),
                Some("attached") => {
                    if let Some(root) = w.contentView() {
                        if root
                            .subviews()
                            .iter()
                            .all(|v| v.isHidden() || v.downcast_ref::<WKWebView>().is_some())
                        {
                            println!("native=ok");
                            w.performClose(None);
                        }
                    }
                }
                Some("mount") => exercise(w, web),
                Some("ready") => {
                    static READY: OnceLock<()> = OnceLock::new();
                    READY.get_or_init(|| {
                        println!("ready_ms={elapsed}");
                        w.setContentSize(objc2_foundation::NSSize::new(1017., 646.));
                        let app = NSApplication::sharedApplication(web.mtm());
                        if let Some(menu) = app
                            .mainMenu()
                            .and_then(|bar| bar.itemAtIndex(0))
                            .and_then(|m| m.submenu())
                        {
                            menu.performActionForItemAtIndex(0);
                        }
                    });
                }
                Some("command") => {
                    if elapsed > 3000 {
                        println!("bridge=ok");
                        w.performClose(None);
                    }
                }
                Some("failed") => {
                    eprintln!("bridge=failed");
                    std::process::exit(1)
                }
                _ => {
                    if env::var_os("DESKTOP_PROBE_NATIVE").is_some() {
                        js(
                            web,
                            r#"if (!document.querySelector('[data-id="term"]'))document.querySelector('.agent')?.click();if(document.documentElement.dataset.host==="native" && document.querySelector('[data-do="view"][data-id="term"]') && document.title!=="mount" && document.title!=="attached"){document.title="mount";document.querySelector('[data-do="view"][data-id="term"]').click()}"#,
                        )
                    }
                }
            },
        )
    }
    pub fn run() -> crate::pty::Result<()> {
        if let Some(socket) = env::var_os("MUYUN_PROBE_SOCKET") {
            return control::run(PathBuf::from(socket));
        }
        let h = PathBuf::from(env::var_os("HOME").ok_or("missing isolated HOME")?);
        let args: Vec<_> = env::args().skip(1).collect();
        if !h.join(".desktop-test-only").is_file()
            || args.len() != 2
            || args[0] != "--session"
            || !args[1].starts_with("desktop-probe-")
            || env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) != Some(h.join("config"))
            || env::var_os("XDG_STATE_HOME").map(PathBuf::from) != Some(h.join("state"))
        {
            return Err(
                "Requires isolated HOME, XDG config/state, marker, and named probe session".into(),
            );
        }
        if env::var_os("DESKTOP_PROBE_STARTUP").is_some() {
            println!("probe_start")
        }
        let _ = START.set(Instant::now());
        if env::var_os("DESKTOP_PROBE_RUNTIME").is_some() {
            if let Ok(mode) = env::var("DESKTOP_PROBE_VISIBLE") {
                control::passive_window(mode == "1")?;
            }
            live::start()
        } else if env::var_os("DESKTOP_PROBE_READER").is_some() {
            later(10, reader)
        } else if env::var_os("DESKTOP_PROBE_SAMPLE").is_some() {
            later(10, sample)
        } else {
            later(10, poll)
        }
        crate::platform::run()
    }
}
#[cfg(target_os = "macos")]
fn main() -> pty::Result<()> {
    probe::run()
}
#[cfg(not(target_os = "macos"))]
fn main() {}
