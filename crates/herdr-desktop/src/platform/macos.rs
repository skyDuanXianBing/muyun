mod assets;
mod catalog;
mod clipboard;
mod drafts;
mod events;
mod files;
mod keys;
mod metrics;
mod overlay;
mod paint;
mod scroll;
mod service;
mod text;
mod web;
use crate::{
    pty::{Output, Pty, PtySize, Result},
    vt::Grid,
};
use ghostty_vt::{ffi, KeyEvent};
use objc2::runtime::{AnyObject, Sel};
use objc2::{
    define_class, msg_send, rc::Retained, runtime::ProtocolObject, DefinedClass, MainThreadMarker,
    MainThreadOnly,
};
use objc2_app_kit::*;
use objc2_foundation::{NSArray, NSAttributedString, NSPoint, NSRange};
use objc2_foundation::{NSNotification, NSObjectProtocol, NSRect, NSSize, NSString};
use paint::{rect, row_rect, Paint, H, W};
use serde_json::json;
use std::{
    cell::RefCell,
    ffi::c_void,
    sync::atomic::{AtomicBool, Ordering},
};

struct Host {
    _lease: overlay::Lease,
    pty: Pty,
    grid: Grid,
    size: PtySize,
}
struct State {
    area: Option<NSRect>,
    defer_resize: bool,
    zoom: f64,
    dark: bool,
    selection: Option<((usize, usize), (usize, usize))>,
    host: Option<Host>,
    notice: String,
    details: Vec<String>,
    frames: Option<metrics::Frames>,
    paint: Paint,
    text: text::Text,
    scroll: [f64; 2],
    motion: scroll::Motion,
    copy_until: Option<std::time::Instant>,
}
struct Ivars(RefCell<State>);
static PENDING: AtomicBool = AtomicBool::new(false);
extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(
        queue: *const c_void,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
}
fn wake() {
    if !PENDING.swap(true, Ordering::AcqRel) {
        // libdispatch's static main queue; no borrowed pointers cross threads.
        unsafe { dispatch_async_f(&raw const _dispatch_main_q, std::ptr::null_mut(), drain) };
    }
}
extern "C" fn drain(_: *mut c_void) {
    probe_frame!(span "main.drain");
    PENDING.store(false, Ordering::Release);
    web::drain();
}
fn size(bounds: NSRect, scale: f64) -> PtySize {
    let cols = (bounds.size.width / W).floor().clamp(1., 1000.) as u16;
    let rows = (bounds.size.height / H).floor().clamp(1., 500.) as u16;
    PtySize {
        cols,
        rows,
        pixel_width: cols.saturating_mul((W * scale).round() as u16),
        pixel_height: rows.saturating_mul((H * scale).round() as u16),
    }
}

define_class!(
    #[unsafe(super(NSView))] #[thread_kind=MainThreadOnly] #[ivars=Ivars]
    struct Canvas;
    unsafe impl NSObjectProtocol for Canvas {}
    unsafe impl NSApplicationDelegate for Canvas {
        #[unsafe(method(applicationShouldTerminate:))]
        fn should_quit(&self,_:&NSApplication)->NSApplicationTerminateReply{web::should_quit()}
        #[unsafe(method(applicationWillTerminate:))]
        fn terminating(&self,_:&NSNotification) {
            web::terminate();
            let mut s=self.ivars().0.borrow_mut();s.host.take();
            if let Some(frames)=s.frames.take(){frames.report();}
        }
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self,_:&NSApplication,_:bool)->bool {
            if let Some(w)=self.window(){if w.isMiniaturized(){w.deminiaturize(None);} w.makeKeyAndOrderFront(None);}
            true
        }
    }
    unsafe impl NSTextInputClient for Canvas {
        #[unsafe(method(insertText:replacementRange:))]
        unsafe fn insert_text(&self, s:&AnyObject, _:NSRange) {self.insert(s);}
        #[unsafe(method(doCommandBySelector:))]
        unsafe fn do_command(&self,_:Sel){self.command();}
        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        unsafe fn set_marked(&self,s:&AnyObject,r:NSRange,_:NSRange){self.mark(s,r);}
        #[unsafe(method(unmarkText))]
        fn unmark(&self){self.clear_mark();}
        #[unsafe(method(selectedRange))]
        fn selected(&self)->NSRange {self.ivars().0.borrow().text.selection.unwrap_or(NSRange::new(0,0))}
        #[unsafe(method(markedRange))]
        fn marked(&self)->NSRange {let s=self.ivars().0.borrow();if s.text.marked.is_empty(){text::NONE}else{NSRange::new(0,s.text.marked.encode_utf16().count())}}
        #[unsafe(method(hasMarkedText))]
        fn has_marked(&self)->bool {!self.ivars().0.borrow().text.marked.is_empty()}
        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        unsafe fn substring(&self,_:NSRange,out:*mut NSRange)->Option<Retained<NSAttributedString>>{if !out.is_null(){unsafe{*out=text::NONE;}} None}
        #[unsafe(method_id(validAttributesForMarkedText))]
        fn attributes(&self)->Retained<NSArray<NSString>>{text::attributes()}
        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        unsafe fn first_rect(&self,_:NSRange,out:*mut NSRange)->NSRect {if !out.is_null(){unsafe{*out=self.markedRange();}} let local=self.convertRect_toView(self.cursor_rect(),None); self.window().map_or(local,|w|w.convertRectToScreen(local))}
        #[unsafe(method(characterIndexForPoint:))]
        fn char_index(&self,_:NSPoint)->usize {text::NONE.location}
    }
    unsafe impl NSWindowDelegate for Canvas {
        #[unsafe(method(windowDidEnterFullScreen:))]
        fn full(&self,_:&NSNotification){web::window_state(self)}
        #[unsafe(method(windowDidExitFullScreen:))]
        fn normal(&self,_:&NSNotification){web::window_state(self)}
        #[unsafe(method(windowDidBecomeKey:))]
        fn focus_in(&self,_:&NSNotification){web::focus(self,true);self.focus(true);}
        #[unsafe(method(windowDidResignKey:))]
        fn focus_out(&self,_:&NSNotification){self.finish_resize();web::focus(self,false);self.focus(false);}
        #[unsafe(method(windowShouldClose:))]
        fn should_close(&self,_:&NSWindow)->bool{web::should_close(self)}
        #[unsafe(method(windowWillClose:))] fn closing(&self,_:&NSNotification) { web::closing(self); }
        #[unsafe(method(windowDidResize:))] fn resized(&self,_:&NSNotification) {if let Err(e)=self.position(){self.fail(e.to_string());}}
        #[unsafe(method(windowDidChangeBackingProperties:))] fn scale_changed(&self,_:&NSNotification) {if let Err(e)=self.position(){self.fail(e.to_string());}}
        #[unsafe(method(windowDidChangeScreen:))]
        fn screen(&self,_:&NSNotification){self.repaint()}
        #[unsafe(method(windowDidChangeOcclusionState:))]
        fn occlusion(&self,_:&NSNotification){self.repaint()}
    }
    impl Canvas {
        #[unsafe(method(resumeDisplay:))]
        fn resume(&self,_:&NSNotification){self.repaint()}
        #[unsafe(method(acceptsFirstResponder))] fn accepts(&self)->bool {true}
        #[unsafe(method(drawRect:))] fn draw(&self,dirty:NSRect) {self.paint_frame(dirty);}
        #[unsafe(method(performKeyEquivalent:))]
        fn equivalent(&self,e:&NSEvent)->bool {
            if !self.isHidden()&&self.window().and_then(|w|w.firstResponder()).is_some_and(|v|v.isKindOfClass(<Canvas as objc2::ClassType>::class()))&&e.modifierFlags().contains(NSEventModifierFlags::Command) && matches!(e.keyCode(),8|9|12|13|24|27|29) {
                self.handle_key(e,false); true
            } else {false}
        }
        #[unsafe(method(keyDown:))] fn down(&self,e:&NSEvent) { self.handle_key(e,false); }
        #[unsafe(method(keyUp:))] fn up(&self,e:&NSEvent) { self.handle_key(e,true); }
        #[unsafe(method(mouseDown:))] fn left_down(&self,e:&NSEvent){self.mouse(e,0,1)}
        #[unsafe(method(mouseUp:))] fn left_up(&self,e:&NSEvent){self.mouse(e,1,1)}
        #[unsafe(method(rightMouseDown:))] fn right_down(&self,e:&NSEvent){self.mouse(e,0,2)}
        #[unsafe(method(rightMouseUp:))] fn right_up(&self,e:&NSEvent){self.mouse(e,1,2)}
        #[unsafe(method(mouseDragged:))] fn left_drag(&self,e:&NSEvent){self.mouse(e,2,1)}
        #[unsafe(method(rightMouseDragged:))] fn right_drag(&self,e:&NSEvent){self.mouse(e,2,2)}
        #[unsafe(method(otherMouseDown:))] fn other_down(&self,e:&NSEvent){self.mouse(e,0,3)}
        #[unsafe(method(otherMouseUp:))] fn other_up(&self,e:&NSEvent){self.mouse(e,1,3)}
        #[unsafe(method(otherMouseDragged:))] fn other_drag(&self,e:&NSEvent){self.mouse(e,2,3)}
        #[unsafe(method(mouseMoved:))] fn moved(&self,e:&NSEvent){self.mouse(e,2,0)}
        #[unsafe(method(scrollWheel:))] fn wheel(&self,e:&NSEvent){self.wheel_event(e)}
    }
);
impl Canvas {
    fn on_screen(&self) -> bool {
        !self.isHidden()
            && self
                .window()
                .is_some_and(|w| w.occlusionState().contains(NSWindowOcclusionState::Visible))
    }
    fn paint_frame(&self, dirty: NSRect) {
        if !self.on_screen() {
            return;
        }
        let b = self.bounds();
        let dirty = objc2_foundation::NSIntersectionRect(dirty, b);
        if dirty.is_empty() {
            return;
        }
        let Some(context) = NSGraphicsContext::currentContext() else {
            return;
        };
        probe_frame!(span "paint");
        let c = context.CGContext();
        let mut s = self.ivars().0.borrow_mut();
        let State {
            paint,
            host,
            notice,
            details,
            text,
            frames,
            selection,
            motion,
            dark,
            ..
        } = &mut *s;
        let dark = *dark;
        let theme = if dark {
            &paint::theme::DARK
        } else {
            &paint::theme::LIGHT
        };
        let start = frames.as_ref().map(|_| std::time::Instant::now());
        if let Some(h) = host {
            paint.grid(&c, b, dirty, &h.grid, motion);
            if let Some((a, z)) = *selection {
                let (first, last) = (a.min(z), a.max(z));
                let (r, g, b_, a_) = if dark {
                    (0.431, 0.643, 0.941, 0.32)
                } else {
                    (0.184, 0.451, 0.847, 0.24)
                };
                objc2_core_graphics::CGContext::set_rgb_fill_color(Some(&c), r, g, b_, a_);
                for row in first.0..=last.0 {
                    let left = if row == first.0 { first.1 } else { 0 };
                    let right = if row == last.0 {
                        last.1 + 1
                    } else {
                        h.size.cols as usize
                    };
                    let r = rect(
                        left as f64 * W,
                        row_rect(b, row).origin.y,
                        right.saturating_sub(left) as f64 * W,
                        H,
                    );
                    objc2_core_graphics::CGContext::fill_rect(Some(&c), r);
                }
            }
            if h.pty.read_only {
                paint.label(
                    &c,
                    rect(b.size.width - 112., b.size.height - H, 112., H),
                    "只读观察",
                    theme.warning(),
                    true,
                    false,
                    false,
                );
            }
            if let Some(pos) = h.grid.cursor.viewport.filter(|_| !text.marked.is_empty()) {
                let x = f64::from(pos.x) * W;
                paint.preedit(
                    &c,
                    rect(x, row_rect(b, pos.y as usize).origin.y, b.size.width - x, H),
                    &text.marked,
                );
            }
        } else {
            let back = theme.background;
            objc2_core_graphics::CGContext::set_rgb_fill_color(
                Some(&c),
                f64::from(back.r) / 255.,
                f64::from(back.g) / 255.,
                f64::from(back.b) / 255.,
                1.,
            );
            objc2_core_graphics::CGContext::fill_rect(Some(&c), dirty);
            for (y, line) in std::iter::once(&*notice).chain(details.iter()).enumerate() {
                paint.label(
                    &c,
                    rect(
                        12.,
                        b.size.height - H * (y + 1) as f64 - 12.,
                        b.size.width - 24.,
                        H,
                    ),
                    line,
                    theme.foreground,
                    y == 0,
                    false,
                    false,
                );
            }
        }
        if let (Some(t), Some(f)) = (start, frames.as_mut()) {
            f.record(t);
        }
    }
    fn fail(&self, message: String) {
        let mut s = self.ivars().0.borrow_mut();
        s.defer_resize = false;
        s.motion.cancel();
        s.details = s.host.take().map(|h| h.grid.excerpt()).unwrap_or_default();
        s.text = Default::default();
        s.copy_until = None;
        s.notice = message;
        drop(s);
        self.setNeedsDisplay(true);
    }
    fn scale(&self) -> f64 {
        self.window().map_or(1., |w| w.backingScaleFactor()) * self.ivars().0.borrow().zoom
    }
    fn repaint(&self) {
        let on_screen = self
            .window()
            .is_some_and(|w| w.occlusionState().contains(NSWindowOcclusionState::Visible));
        web::visibility(self, on_screen);
        if on_screen {
            let _ = self.position();
            web::focus(self, self.window().is_some_and(|w| w.isKeyWindow()));
            if let Some(root) = unsafe { self.superview() } {
                root.setNeedsDisplay(true)
            }
            wake()
        }
    }
    fn resize_host(&self) -> Result<()> {
        let scale = self.scale();
        let size = size(self.bounds(), scale);
        let mut s = self.ivars().0.borrow_mut();
        if let Some(h) = s.host.as_mut() {
            if h.size != size {
                probe_frame!(span "grid.resize");
                h.pty.resize(size)?;
                h.grid.resize(
                    size.cols,
                    size.rows,
                    (W * scale).round() as u32,
                    (H * scale).round() as u32,
                )?;
                h.size = size;
                h.grid.refresh()?;
                self.setNeedsDisplay(true);
            }
        }
        Ok(())
    }
    fn drain(&self) -> Result<()> {
        let mut s = self.ivars().0.borrow_mut();
        let State { host, motion, .. } = &mut *s;
        let Some(h) = host.as_mut() else {
            return Ok(());
        };
        probe_frame!(span "terminal.drain");
        let started = std::time::Instant::now();
        let mut bytes = 0;
        let mut closed = None;
        while let Ok(out) = h.pty.output.try_recv() {
            match out {
                Output::Bytes(b) => {
                    bytes += b.len();
                    probe_frame!(incoming());
                    probe_frame!(span "vt.write");
                    h.grid.terminal.write(&b);
                }
                Output::Closed(reason) => {
                    closed = Some(reason);
                    break;
                }
            }
            if bytes >= 256 * 1024 || started.elapsed() >= std::time::Duration::from_millis(6) {
                wake();
                break;
            }
        }
        if bytes > 0 {
            let (rows, shifted) = motion.refresh(&mut h.grid)?;
            probe_frame!(dirty(rows.len()));
            // AppKit coalesces these asynchronous requests for the next draw.
            // Keep the VT current while hidden; showing the canvas invalidates
            // it in full, even if no more output ever arrives.
            if shifted && self.on_screen() {
                self.setNeedsDisplay(true);
            } else if !rows.is_empty() && self.on_screen() {
                let bounds = self.bounds();
                let mut pending = rows.into_iter().peekable();
                while let Some(first) = pending.next() {
                    let mut last = first;
                    while pending.next_if_eq(&(last + 1)).is_some() {
                        last += 1
                    }
                    let mut band = row_rect(bounds, last);
                    band.size.height = H * ((last - first + 1) as f64);
                    self.setNeedsDisplayInRect(band);
                }
            }
            let writes = h.grid.terminal.take_clipboard_writes();
            if !writes.is_empty()
                && s.copy_until
                    .take()
                    .is_some_and(|t| std::time::Instant::now() <= t)
            {
                if let Some(last) = writes.last() {
                    clipboard::copy(&NSPasteboard::generalPasteboard(), last);
                }
            }
            drop(s);
            if shifted {
                self.schedule_settle();
            }
            if self.hasMarkedText() {
                if let Some(ctx) = self.inputContext() {
                    ctx.invalidateCharacterCoordinates();
                }
            }
        } else {
            drop(s);
        }
        if let Some(reason) = closed {
            self.fail(reason);
        }
        Ok(())
    }
    fn handle_key(&self, e: &NSEvent, up: bool) {
        self.settle_scroll();
        if self.isHidden() || self.ivars().0.borrow().host.is_none() {
            return;
        }
        if !up
            && e.modifierFlags().contains(NSEventModifierFlags::Command)
            && matches!(e.keyCode(), 13 | 12)
        {
            if let Some(w) = self.window() {
                w.performClose(None);
            }
            return;
        }
        if up
            && self
                .ivars()
                .0
                .borrow_mut()
                .text
                .suppress
                .remove(&e.keyCode())
        {
            return;
        }
        if !up && self.shortcut(e) {
            self.ivars()
                .0
                .borrow_mut()
                .text
                .suppress
                .insert(e.keyCode());
            return;
        }
        if !up {
            match self.ime_key(e) {
                Ok(true) => return,
                Ok(false) => {}
                Err(err) => {
                    self.fail(err.to_string());
                    return;
                }
            }
        }
        match self.encoded_key(e, up) {
            Ok(bytes) => self.send_bytes(bytes),
            Err(err) => self.fail(err.to_string()),
        }
    }
    fn encoded_key(&self, e: &NSEvent, up: bool) -> Result<Vec<u8>> {
        let mut s = self.ivars().0.borrow_mut();
        let Some(h) = s.host.as_mut() else {
            return Ok(vec![]);
        };
        let chars = e.characters().map(|s| s.to_string()).unwrap_or_default();
        let base = e
            .charactersIgnoringModifiers()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let mut k = KeyEvent::new()?;
        k.set_action(if up {
            ffi::GhosttyKeyAction_GHOSTTY_KEY_ACTION_RELEASE
        } else if e.isARepeat() {
            ffi::GhosttyKeyAction_GHOSTTY_KEY_ACTION_REPEAT
        } else {
            ffi::GhosttyKeyAction_GHOSTTY_KEY_ACTION_PRESS
        });
        k.set_key(keys::physical(e.keyCode()));
        k.set_mods(keys::mods(e));
        if let Some(c) = base.chars().next() {
            k.set_unshifted_codepoint(c.to_ascii_lowercase() as u32);
        }
        if !chars.is_empty()
            && chars
                .chars()
                .all(|c| !c.is_control() && !(0xf700..=0xf8ff).contains(&(c as u32)))
        {
            k.set_utf8(&chars);
        }
        h.grid.keys.set_from_terminal(&h.grid.terminal);
        h.grid.keys.set_macos_option_as_alt(true);
        Ok(h.grid.keys.encode(&k)?)
    }
    fn mouse(&self, e: &NSEvent, action: ffi::GhosttyMouseAction, button: ffi::GhosttyMouseButton) {
        if button < 4 && action == 0 {
            self.settle_scroll();
        }
        if action == 1 {
            self.allow_copy();
        }
        if let Err(err) = self.send_mouse(e, action, button) {
            self.fail(err.to_string());
        }
    }
    fn send_mouse(
        &self,
        e: &NSEvent,
        action: ffi::GhosttyMouseAction,
        button: ffi::GhosttyMouseButton,
    ) -> Result<()> {
        let point = self.convertPoint_fromView(e.locationInWindow(), None);
        let b = self.bounds();
        let mut s = self.ivars().0.borrow_mut();
        let Some(h) = s.host.as_ref() else {
            return Ok(());
        };
        let x = (point.x / W).floor().clamp(0., f64::from(h.size.cols - 1)) as usize;
        let y = ((b.size.height - point.y) / H)
            .floor()
            .clamp(0., f64::from(h.size.rows - 1)) as usize;
        if button == 1
            && (e.modifierFlags().contains(NSEventModifierFlags::Shift)
                || s.selection.is_some() && action != 0)
        {
            let start = if action == 0 {
                (y, x)
            } else {
                s.selection.map_or((y, x), |p| p.0)
            };
            s.selection = Some((start, (y, x)));
            self.setNeedsDisplay(true);
            return Ok(());
        }
        if h.pty.read_only {
            return Ok(());
        }
        let command = if button >= 4 {
            if button > 5 {
                return Ok(());
            }
            json!({"type":"terminal.scroll","direction":if button==4{"up"}else{"down"},"column":x,"row":y,"lines":1})
        } else {
            json!({"type":"terminal.mouse","column":x,"row":y,"button":match button{2=>"right",3=>"middle",_=>"left"},"action":match action{0=>"down",1=>"up",_ if button==0=>"move",_=>"drag"}})
        };
        if button != 0 || e.r#type() != NSEventType::MouseMoved {
            h.pty.input.try_send(command)?;
        }
        if action == 0 && s.selection.take().is_some() {
            self.setNeedsDisplay(true)
        }
        Ok(())
    }
}
pub fn run() -> Result<()> {
    metrics::start();
    let mtm = MainThreadMarker::new().ok_or("AppKit requires main thread")?;
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    create_window(mtm, None)?;
    app.activate();
    app.run();
    Ok(())
}

fn create_window(mtm: MainThreadMarker, session: Option<serde_json::Value>) -> Result<()> {
    let service = service::Service::start(session.clone());
    let app = NSApplication::sharedApplication(mtm);
    let r = rect(0., 0., if session.is_some() { 900. } else { 1080. }, 684.);
    let w = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            r,
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable
                | NSWindowStyleMask::FullSizeContentView,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { w.setReleasedWhenClosed(false) };
    let v = Canvas::alloc(mtm).set_ivars(Ivars(RefCell::new(State {
        area: None,
        defer_resize: false,
        zoom: 1.,
        dark: true,
        selection: None,
        host: None,
        notice: "Connecting…".into(),
        details: Vec::new(),
        frames: (std::env::var("HERDR_DESKTOP_FRAME_STATS").as_deref() == Ok("1"))
            .then(metrics::Frames::default),
        paint: Paint::new(),
        text: Default::default(),
        scroll: [0.; 2],
        motion: Default::default(),
        copy_until: None,
    })));
    let v: Retained<Canvas> = unsafe { msg_send![super(v),initWithFrame:r] };
    unsafe {
        NSWorkspace::sharedWorkspace()
            .notificationCenter()
            .addObserver_selector_name_object(
                &v,
                objc2::sel!(resumeDisplay:),
                Some(NSWorkspaceDidWakeNotification),
                None,
            );
    }
    w.setAcceptsMouseMovedEvents(true);
    w.setContentMinSize(NSSize::new(760., 480.));
    w.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    w.setTitlebarAppearsTransparent(true);
    // The page draws the 52 pt header. An empty unified toolbar lets AppKit
    // center the native buttons on that row, including after full-screen exit.
    w.setToolbarStyle(NSWindowToolbarStyle::Unified);
    w.setToolbar(Some(&NSToolbar::new(mtm)));
    w.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
    let root = NSView::initWithFrame(NSView::alloc(mtm), r);
    w.setContentView(Some(&root));
    metrics::mark("window");
    web::install(&w, &root, &v, service, session.clone())?;
    metrics::mark("web_view");
    // macOS 14+ does not clip a plain NSView by default. A parent redraw
    // must never let terminal cells or the background cover adjacent controls.
    v.setClipsToBounds(true);
    v.setHidden(true);
    root.addSubview(&v);
    w.setDelegate(Some(ProtocolObject::from_ref(&*v)));
    if app.delegate().is_none() {
        app.setDelegate(Some(ProtocolObject::from_ref(&*v)));
    }
    w.setTitle(&NSString::from_str(env!("CFBundleDisplayName")));
    web::restore_frame(&w, session.as_ref());
    // AppKit can offset the first order-front even for a validated, fully
    // visible frame. Apply the saved origin once after ordering, never on focus.
    let origin = w.frame().origin;
    w.makeKeyAndOrderFront(None);
    if w.frame().origin != origin {
        w.setFrameOrigin(origin);
    }
    web::visibility(
        &v,
        w.occlusionState().contains(NSWindowOcclusionState::Visible),
    );
    Ok(())
}
