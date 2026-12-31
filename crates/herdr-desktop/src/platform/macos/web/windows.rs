//! AppKit owns the page registry. Never hold a registry borrow over WebKit,
//! notification or focus callbacks: closing a window can synchronously focus another.
use super::*;
use crate::platform::macos::Canvas;
use std::{
    hash::{Hash, Hasher},
    rc::Rc,
};

pub(super) mod closing;
pub(in crate::platform::macos) use closing::{should_close, should_quit};
struct Page {
    flush: closing::Flush,
    window: Retained<NSWindow>,
    bridge: Retained<Bridge>,
    view: Retained<WKWebView>,
    menu: Retained<NSMenu>,
}
thread_local! {static PAGES:RefCell<Vec<Rc<Page>>>=const{RefCell::new(Vec::new())};}
fn pages() -> Vec<Rc<Page>> {
    PAGES.with_borrow(Clone::clone)
}
fn find(canvas: &Canvas) -> Option<Rc<Page>> {
    PAGES.with_borrow(|pages| {
        pages
            .iter()
            .find(|p| ptr::eq(&*p.bridge.ivars().canvas, canvas))
            .cloned()
    })
}
pub(super) fn register(window: &NSWindow, bridge: Retained<Bridge>, view: Retained<WKWebView>) {
    let menu = menu(&bridge);
    let page = Rc::new(Page {
        flush: Default::default(),
        window: window.retain(),
        bridge,
        view,
        menu,
    });
    PAGES.with_borrow_mut(|v| v.push(page.clone()));
    NSApplication::sharedApplication(window.mtm()).setMainMenu(Some(&page.menu));
}
// NSWindow's autosave domain is process-wide and AppKit may cascade a reused
// name while its old window is still alive. Keep exact frames under this HOME.
fn frame_path(session: Option<&Value>) -> Option<std::path::PathBuf> {
    let launch = crate::pty::Launch::bundled().ok()?;
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    launch.session.hash(&mut hash);
    session.map(|s| s["id"].as_str()).hash(&mut hash);
    Some(
        std::path::PathBuf::from(std::env::var_os("HOME")?)
            .join("Library/Application Support")
            .join(env!("CFBundleIdentifier"))
            .join("frames")
            .join(format!("{:016x}.json", hash.finish())),
    )
}
pub(in crate::platform::macos) fn restore_frame(window: &NSWindow, session: Option<&Value>) {
    let saved = frame_path(session).and_then(|path| {
        let file = std::fs::File::open(path).ok()?;
        serde_json::from_reader::<_, [f64; 4]>(std::io::Read::take(file, 512)).ok()
    });
    if let Some([x, y, w, h]) = saved {
        for screen in NSScreen::screens(window.mtm()) {
            let area = screen.visibleFrame();
            if w >= 760.
                && h >= 480.
                && w <= area.size.width
                && h <= area.size.height
                && x >= area.origin.x
                && y >= area.origin.y
                && x + w <= area.origin.x + area.size.width
                && y + h <= area.origin.y + area.size.height
            {
                window.setFrame_display(NSRect::new(NSPoint::new(x, y), NSSize::new(w, h)), false);
                return;
            }
        }
    }
    window.center();
}
fn save_frame(page: &Page) {
    if page
        .window
        .styleMask()
        .contains(NSWindowStyleMask::FullScreen)
    {
        return;
    }
    let Some(path) = frame_path(page.bridge.ivars().session.as_ref()) else {
        return;
    };
    let Some(dir) = path.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let Ok(mut file) = tempfile::NamedTempFile::new_in(dir) else {
        return;
    };
    let f = page.window.frame();
    if serde_json::to_writer(
        &mut file,
        &[f.origin.x, f.origin.y, f.size.width, f.size.height],
    )
    .is_ok()
    {
        let _ = file.persist(&path);
    }
}
pub(super) fn open(mtm: MainThreadMarker, session: Value) -> Response {
    let id = string(&session, "id", 256)?;
    if let Some(p) = pages().into_iter().find(|p| {
        p.bridge
            .ivars()
            .session
            .as_ref()
            .is_some_and(|v| v["id"] == id)
    }) {
        if p.window.isMiniaturized() {
            p.window.deminiaturize(None);
        }
        p.window.makeKeyAndOrderFront(None);
    } else {
        super::super::create_window(mtm, Some(session)).map_err(|_| error("unavailable"))?;
    }
    Ok(json!({}))
}
pub(in crate::platform::macos) fn drain() {
    let all = pages();
    draft_events(&all);
    for page in &all {
        page.bridge.drain(&page.view);
        let canvas = &page.bridge.ivars().canvas;
        if let Err(e) = canvas.drain() {
            canvas.fail(e.to_string())
        }
    }
    closing::poll(&all);
}
pub(super) fn flush_draft_events() {
    draft_events(&pages());
}
fn draft_events(all: &[Rc<Page>]) {
    for (origin, data) in crate::platform::macos::drafts::changes() {
        for page in all {
            if !origin
                .as_ref()
                .is_some_and(|o| std::sync::Arc::ptr_eq(o, &page.bridge.ivars().service.page))
            {
                page.bridge.event("draft.changed", data.clone());
            }
        }
    }
}
fn shutdown(page: &Page) {
    save_frame(page);
    let state = page.bridge.ivars();
    state.service.visible.store(false, Ordering::Release);
    page.bridge.reset();
    state.service.uploads.close();
    // SAFETY: handlers were installed on this view's private controller.
    unsafe {
        page.view.stopLoading();
        page.view.setNavigationDelegate(None);
        page.view
            .configuration()
            .userContentController()
            .removeAllScriptMessageHandlers();
    }
    page.window.setDelegate(None);
    let mut canvas = state.canvas.ivars().0.borrow_mut();
    if let Some(frames) = canvas.frames.take() {
        frames.report();
    }
}
pub(in crate::platform::macos) fn closing(canvas: &Canvas) {
    let Some(page) = find(canvas) else { return };
    PAGES.with_borrow_mut(|p| p.retain(|v| !Rc::ptr_eq(v, &page)));
    shutdown(&page);
    let app = NSApplication::sharedApplication(canvas.mtm());
    let others = pages();
    if let Some(next) = others
        .iter()
        .find(|p| p.window.isKeyWindow())
        .or_else(|| others.first())
    {
        app.setDelegate(Some(ProtocolObject::from_ref(&*next.bridge.ivars().canvas)));
        app.setMainMenu(Some(&next.menu));
    } else {
        app.terminate(None)
    }
}
pub(in crate::platform::macos) fn terminate() {
    let all = PAGES.with_borrow_mut(std::mem::take);
    for page in all {
        shutdown(&page)
    }
}
pub(in crate::platform::macos) fn focus_page(canvas: &Canvas) {
    if let Some(p) = find(canvas) {
        p.window.makeFirstResponder(Some(&p.view));
    }
}
pub(super) fn visibility(canvas: &Canvas, on_screen: bool) {
    if let Some(p) = find(canvas) {
        let service = &p.bridge.ivars().service;
        if service.on_screen.swap(on_screen, Ordering::AcqRel) != on_screen {
            service.files.focus(on_screen);
        }
    }
}
pub(in crate::platform::macos) fn focus(canvas: &Canvas, visible: bool) {
    if let Some(p) = find(canvas) {
        let service = &p.bridge.ivars().service;
        if visible && !service.visible.load(Ordering::Acquire) {
            NSApplication::sharedApplication(canvas.mtm()).setMainMenu(Some(&p.menu));
        }
        service.visible.store(visible, Ordering::Release);
        service.refresh.store(visible, Ordering::Release);
    }
}
pub(super) fn state(window: &NSWindow) -> Value {
    json!({"fullscreen":window.styleMask().contains(NSWindowStyleMask::FullScreen),"pinned":window.level()==NSFloatingWindowLevel})
}
pub(in crate::platform::macos) fn window_state(canvas: &Canvas) {
    if let Some(p) = find(canvas) {
        p.bridge.event("window.state", state(&p.window))
    }
}
pub(super) fn preferences(origin: &Bridge, patch: &Value) {
    for p in pages() {
        if !ptr::eq(&*p.bridge, origin) {
            p.bridge.event("prefs.changed", json!({"patch":patch}))
        }
    }
}
impl Bridge {
    pub(super) fn event(&self, name: &str, data: Value) {
        self.batch(json!([{"event":name,"data":data}]))
    }
    pub(super) fn batch(&self, events: Value) {
        if !self.ivars().ready.get() {
            return;
        }
        let Some(p) = find(&self.ivars().canvas) else {
            return;
        };
        if let Some(batch) = object(&events) {
            let args = NSDictionary::from_slices(&[&*NSString::from_str("batch")], &[&*batch]);
            // SAFETY: app UI only, static code and structured event parameters.
            unsafe {
                p.view
                    .callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                        &NSString::from_str("window.hostReceive(batch)"),
                        Some(&args),
                        None,
                        &WKContentWorld::pageWorld(self.mtm()),
                        None,
                    );
            }
        }
    }
}
