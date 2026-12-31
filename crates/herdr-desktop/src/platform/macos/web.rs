use super::{
    assets::{self, INDEX},
    clipboard,
    service::*,
};
use block2::{DynBlock, RcBlock};
use objc2::{
    define_class,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
    sel, AnyThread, DefinedClass, MainThreadOnly, Message,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_web_kit::*;
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ptr,
    sync::atomic::Ordering,
};

unsafe extern "C" {
    fn muyun_sidebar_create(frame: NSRect, config: *const WKWebViewConfiguration)
        -> *mut WKWebView;
    fn muyun_take_drop(view: *const WKWebView) -> *mut NSString;
    fn muyun_prefer_display_refresh(config: *const WKWebViewConfiguration);
}

// All WebViews, including isolated previews, start with this configuration.
// WebKit still decides when to throttle for visibility, power and display.
pub(super) fn configuration(mtm: MainThreadMarker) -> Retained<WKWebViewConfiguration> {
    // SAFETY: the marker guarantees WebKit is initialized on the main thread.
    let config = unsafe { WKWebViewConfiguration::new(mtm) };
    // SAFETY: main-thread, valid object borrowed only during this call.
    // The Objective-C shim checks the optional SPI and catches exceptions.
    unsafe { muyun_prefer_display_refresh(Retained::as_ptr(&config)) };
    config
}

mod preview;
mod windows;
pub(super) use windows::{
    closing, drain, focus, focus_page, restore_frame, should_close, should_quit, terminate,
    window_state,
};
type Reply = dyn Fn(*mut AnyObject, *mut NSString);
type Task = ProtocolObject<dyn WKURLSchemeTask>;
struct Pending {
    init: bool,
    ending: bool,
    reply: RcBlock<Reply>,
}
struct State {
    canvas: Retained<super::Canvas>,
    session: Option<Value>,
    preview: preview::Preview,
    service: Service,
    sessions: Retained<NSMenu>,
    commands: RefCell<Vec<Retained<NSMenuItem>>>,
    menu_caps: RefCell<Value>,
    serial: Cell<u64>,
    ready: Cell<bool>,
    pending: RefCell<HashMap<u64, Pending>>,
    tasks: RefCell<HashMap<u64, Retained<Task>>>,
}
fn url(u: Option<Retained<NSURL>>) -> String {
    u.and_then(|u| u.absoluteString())
        .map(|s| s.to_string())
        .unwrap_or_default()
}
fn trusted(main: bool, scheme: &str, host: &str, port: isize, frame: &str, view: &str) -> bool {
    main && scheme == "app-ui" && host == "ui" && port == 0 && frame == INDEX && view == INDEX
}
fn object(value: &Value) -> Option<Retained<AnyObject>> {
    probe_frame!(span "bridge.encode");
    let data = NSData::from_vec(serde_json::to_vec(value).ok()?);
    NSJSONSerialization::JSONObjectWithData_options_error(&data, NSJSONReadingOptions::empty()).ok()
}
fn answer(reply: &DynBlock<Reply>, result: Response) {
    let obj = object(&envelope(result));
    reply.call((
        obj.as_ref()
            .map_or(ptr::null_mut(), |o| Retained::as_ptr(o).cast_mut()),
        ptr::null_mut(),
    ))
}
fn decode(body: &AnyObject) -> Option<Value> {
    probe_frame!(span "bridge.decode");
    unsafe {
        if !NSJSONSerialization::isValidJSONObject(body) {
            return None;
        }
        let data = NSJSONSerialization::dataWithJSONObject_options_error(
            body,
            NSJSONWritingOptions::empty(),
        )
        .ok()?;
        if data.length() > super::files::attachments::MAX_WIRE {
            return None;
        }
        let v: Value = serde_json::from_slice(data.as_bytes_unchecked()).ok()?;
        (data.length() <= 4 * 1024 * 1024 || v["method"] == "attachments.add").then_some(v)
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind=MainThreadOnly]
    #[ivars=State]
    struct Bridge;
    unsafe impl NSObjectProtocol for Bridge {}
    unsafe impl WKScriptMessageHandlerWithReply for Bridge{
        #[unsafe(method(userContentController:didReceiveScriptMessage:replyHandler:))]
        unsafe fn receive(&self,_:&WKUserContentController,m:&WKScriptMessage,reply:&DynBlock<Reply>){
            let f=m.frameInfo();let origin=f.securityOrigin();
            let valid=trusted(f.isMainFrame(),&origin.protocol().to_string(),&origin.host().to_string(),origin.port(),&url(f.request().URL()),&url(m.webView().and_then(|v|v.URL())));
            if valid{
                if let (Some(body),Some(window))=(decode(&m.body()),m.webView().and_then(|v|v.window())){
                    let mut body=body;
                    if let Some(view)=m.webView().filter(|_|matches!(body["method"].as_str(),Some("app.init"|"folder.dropped"))){
                        // SAFETY: only the main application view installs this handler.
                        // The subclass transfers a +1 string or nil and consumes the drop.
                        let result=unsafe{Retained::from_raw(muyun_take_drop(Retained::as_ptr(&view)))};
                        if body["method"]=="folder.dropped"{
                            let paths=result.and_then(|s|serde_json::from_str::<Value>(&s.to_string()).ok()).unwrap_or_else(||json!([]));
                            body["params"]=json!({"paths":paths});
                        }
                    }
                    if let (Some(method @ ("web.open"|"web.update"|"web.close"|"web.go")),Some(owner))=(body["method"].as_str(),m.webView()){
                        if !self.ivars().ready.get(){return answer(reply,Err(error("denied")))}
                        return answer(reply,self.ivars().preview.request(&owner,method,&body["params"]))
                    }
                    return self.handle(body,&window,reply)
                }
            }
            answer(reply,Err(error("denied")))
        }
    }
    unsafe impl WKNavigationDelegate for Bridge{
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        unsafe fn action(&self,_:&WKWebView,a:&WKNavigationAction,decide:&DynBlock<dyn Fn(WKNavigationActionPolicy)>){
            let pass=!a.shouldPerformDownload() && a.targetFrame().is_some_and(|f| assets::allowed(&url(a.request().URL()),f.isMainFrame()));
            decide.call((if pass{WKNavigationActionPolicy::Allow}else{WKNavigationActionPolicy::Cancel},))
        }
        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        unsafe fn response(&self,_:&WKWebView,r:&WKNavigationResponse,decide:&DynBlock<dyn Fn(WKNavigationResponsePolicy)>){
            let pass=r.canShowMIMEType() && assets::allowed(&url(r.response().URL()),r.isForMainFrame());
            decide.call((if pass{WKNavigationResponsePolicy::Allow}else{WKNavigationResponsePolicy::Cancel},))
        }
        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        unsafe fn starting(&self,_:&WKWebView,_:Option<&WKNavigation>){self.reset()}
        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        unsafe fn terminated(&self,w:&WKWebView){self.reset();w.reload();}
    }
    unsafe impl WKURLSchemeHandler for Bridge{
        #[unsafe(method(webView:startURLSchemeTask:))]
        unsafe fn start(&self,_:&WKWebView,t:&Task){
            let id=self.next();
            let u=url(t.request().URL());
            if u==INDEX{super::metrics::mark("static_start")}
            if self.ivars().service.assets.try_send((id,u)).is_err(){return fail(t)}
            self.ivars().tasks.borrow_mut().insert(id,t.retain());
        }
        #[unsafe(method(webView:stopURLSchemeTask:))]
        unsafe fn stop(&self,_:&WKWebView,t:&Task){
            self.ivars().tasks.borrow_mut().retain(|_,v|!ptr::eq(&**v,t));
        }
    }
    impl Bridge{
        #[unsafe(method(openSession:))]
        fn open_session(&self,item:&NSMenuItem){
            if let Some(session)=item.representedObject().and_then(|o|decode(&o)){
                self.event("app.command",json!({"command":"open-session","session":session}))
            }
        }
        #[unsafe(method(routeCommand:))]
        fn route(&self,item:&NSMenuItem){
            if let Some((_,_,command))=COMMANDS.get(item.tag() as usize){self.event("app.command",json!({"command":command}))}
        }
    }
);
fn fail(t: &Task) {
    unsafe {
        t.didFailWithError(&NSError::errorWithDomain_code_userInfo(
            &NSString::from_str(env!("CFBundleIdentifier")),
            1,
            None,
        ))
    }
}
fn finish(t: &Task, asset: Option<assets::Asset>) {
    unsafe {
        let (Some(asset), Some(u)) = (asset, t.request().URL()) else {
            return fail(t);
        };
        let header = NSDictionary::from_slices(
            &[
                &*NSString::from_str("Content-Type"),
                &*NSString::from_str("X-Content-Type-Options"),
                &*NSString::from_str("Cache-Control"),
            ],
            &[
                &*NSString::from_str(asset.mime),
                &*NSString::from_str("nosniff"),
                &*NSString::from_str("no-store"),
            ],
        );
        let Some(response) = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
            NSHTTPURLResponse::alloc(),
            &u,
            200,
            None,
            Some(&header),
        ) else {
            return fail(t);
        };
        t.didReceiveResponse(&response);
        t.didReceiveData(&NSData::from_vec(asset.data));
        t.didFinish()
    }
}
impl Bridge {
    fn enable_commands(&self, caps: Option<&Value>, live: Option<&Value>) {
        let s = self.ivars();
        if let Some(caps) = caps {
            *s.menu_caps.borrow_mut() = caps.clone()
        }
        let caps = s.menu_caps.borrow();
        for (item, (_, _, command)) in s.commands.borrow().iter().zip(COMMANDS) {
            let on = match *command {
                "stop" => live.is_some_and(|v| v["can"]["stop"] == true),
                "attach" => {
                    caps["attachments"] == true
                        && (caps["newControls"] == true
                            || live.is_some_and(|v| v["can"]["attach"] == true))
                }
                "rename-session" => caps["sessionRename"] == true,
                "add-folder" => caps["projectAdd"] == true,
                "new-tag" => caps["tagManage"] == true,
                "new-project" => caps["projectCreate"] == true,
                "clone-project" => caps["projectClone"] == true,
                "changes" => caps["changes"] == true,
                "web-preview" => caps["webPreview"] == true,
                "session-window" => caps["sessionWindow"] == true,
                "pin-window" => caps["windowPin"] == true,
                _ => true,
            };
            item.setHidden(!on)
        }
    }
    fn sessions(&self, agents: &Value) {
        let menu = &self.ivars().sessions;
        menu.removeAllItems();
        for agent in agents.as_array().into_iter().flatten() {
            let Some(session) = object(agent) else {
                continue;
            };
            let label = agent["title"]
                .as_str()
                .unwrap_or("未命名会话")
                .chars()
                .take(72)
                .collect::<String>();
            unsafe {
                let item = menu.addItemWithTitle_action_keyEquivalent(
                    &NSString::from_str(&label),
                    Some(sel!(openSession:)),
                    &NSString::new(),
                );
                item.setRepresentedObject(Some(&session));
                item.setTarget(Some(self));
            }
        }
    }
    fn next(&self) -> u64 {
        let n = self.ivars().serial.get() + 1;
        self.ivars().serial.set(n);
        n
    }
    fn reset(&self) {
        let s = self.ivars();
        s.preview.close();
        s.service.originals.revoke();
        s.ready.set(false);
        self.enable_commands(Some(&Value::Null), None);
        s.sessions.removeAllItems();
        s.service.terminal.store(0, Ordering::Release);
        super::overlay::detach(&s.canvas);
        s.service.first.reset();
        s.service.answers.revoke(None);
        s.service.page.fetch_add(1, Ordering::AcqRel);
        for (_, pending) in s.pending.take() {
            answer(&pending.reply, Err(error("unavailable")))
        }
    }
    fn pick(&self, window: &NSWindow, reply: &DynBlock<Reply>, folder: Option<&Value>) {
        if window.attachedSheet().is_some() {
            return answer(reply, Err(error("busy")));
        }
        let panel = NSOpenPanel::openPanel(self.mtm());
        let folders = folder.is_some();
        panel.setCanChooseDirectories(folders);
        panel.setCanChooseFiles(!folders);
        if !folders {
            let extensions = ["png", "jpg", "jpeg", "webp"].map(NSString::from_str);
            // Use the extension API here to avoid a new binding dependency.
            // Actual file type is rechecked from bytes by the upload worker.
            #[allow(deprecated)]
            panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&extensions)));
        }
        panel.setAllowsMultipleSelection(folder.is_none_or(|v| v["purpose"] == "add"));
        if let Some(p) = folder {
            panel.setCanCreateDirectories(true);
            if let Some(start) = p["start"]
                .as_str()
                .filter(|s| s.starts_with('/') && s.len() <= 4096 && !s.contains('\0'))
            {
                panel.setDirectoryURL(Some(&NSURL::fileURLWithPath_isDirectory(
                    &NSString::from_str(start),
                    true,
                )));
            }
        }
        panel.setResolvesAliases(false);
        let id = self.next();
        let page = self.ivars().service.page.load(Ordering::Acquire);
        self.ivars().pending.borrow_mut().insert(
            id,
            Pending {
                init: false,
                ending: false,
                reply: reply.copy(),
            },
        );
        let dialog = panel.clone();
        let bridge = self.retain();
        let completion = RcBlock::new(move |result: NSModalResponse| {
            let s = bridge.ivars();
            if s.service.page.load(Ordering::Acquire) != page {
                return;
            }
            let result = if result == NSModalResponseOK {
                let urls = dialog.URLs();
                let paths = urls
                    .iter()
                    .map(|url| {
                        if !url.isFileURL() {
                            return None;
                        }
                        Some(std::path::PathBuf::from(url.path()?.to_string()))
                    })
                    .collect::<Option<Vec<_>>>();
                if let Some(paths) = paths.as_ref().filter(|_| folders) {
                    let job = Job {
                        page,
                        id,
                        method: "folder.pick".into(),
                        params: json!({"paths":paths}),
                    };
                    if s.service.jobs.try_send(job).is_ok() {
                        return;
                    }
                    Err(error("busy"))
                } else if let Some(paths) = paths {
                    let job = Job {
                        page,
                        id,
                        method: "attachments.pick".into(),
                        params: json!({}),
                    };
                    if s.service.uploads.submit(job, Some(paths)) {
                        return;
                    }
                    Err(error("busy"))
                } else {
                    Err(error("denied"))
                }
            } else if result == NSModalResponseCancel {
                Ok(if folders {
                    json!({"folders":[]})
                } else {
                    json!({"files":[]})
                })
            } else {
                Err(error("unavailable"))
            };
            let pending = s.pending.borrow_mut().remove(&id);
            if let Some(p) = pending {
                answer(&p.reply, result)
            }
        });
        panel.beginSheetModalForWindow_completionHandler(window, &completion);
    }
    fn handle(&self, mut body: Value, window: &NSWindow, reply: &DynBlock<Reply>) {
        probe_frame!(span "bridge.handle");
        let mut p = body.get_mut("params").map(Value::take).unwrap_or_default();
        let Ok(method) = string(&body, "method", 64) else {
            return answer(reply, Err(error("denied")));
        };
        if p.is_null() {
            p = json!({})
        }
        if !p.is_object() {
            return answer(reply, Err(error("denied")));
        }
        let s = self.ivars();
        let init = method == "app.init";
        if init {
            super::metrics::mark("init_request")
        }
        if init {
            self.reset()
        }
        if method == "session.close" {
            s.service.answers.revoke(p["sessionId"].as_str());
        }
        if method == "prompt.answer" {
            if s.canvas
                .ivars()
                .0
                .borrow()
                .host
                .as_ref()
                .is_some_and(|h| h.pty.read_only)
            {
                return answer(reply, Err(error("read_only")));
            }
            if let Err(e) = s.service.answers.check(&p) {
                return answer(reply, Err(e));
            }
        }
        if matches!(method, "session.open" | "session.close") {
            s.service.originals.revoke();
            self.enable_commands(None, None)
        }
        let app = NSApplication::sharedApplication(self.mtm());
        let ok = match method {
            "app.closeReady" => {
                windows::closing::ready(self);
                true
            }
            "session.cancelCreate" => {
                let Ok(client) = string(&p, "clientId", 128) else {
                    return answer(reply, Err(error("denied")));
                };
                s.service.first.cancel(client);
                true
            }
            "window.pin" => {
                let Some(on) = p["on"].as_bool() else {
                    return answer(reply, Err(error("denied")));
                };
                window.setLevel(if on {
                    NSFloatingWindowLevel
                } else {
                    NSNormalWindowLevel
                });
                let data = windows::state(window);
                self.event("window.state", data.clone());
                return answer(reply, Ok(json!({"pinned":data["pinned"]})));
            }
            "attachments.pick" => return self.pick(window, reply, None),
            "folder.pick" if matches!(p["purpose"].as_str(), Some("add" | "parent")) => {
                return self.pick(window, reply, Some(&p))
            }
            "folder.pick" => return answer(reply, Err(error("denied"))),
            "terminal.detach" => {
                s.service.terminal.store(0, Ordering::Release);
                super::overlay::detach(&s.canvas);
                true
            }
            "terminal.update" => return answer(reply, super::overlay::update(&s.canvas, &p)),
            "window.zoom" => {
                window.zoom(None);
                true
            }
            "window.drag" => {
                if let Some(e) = window.currentEvent().filter(|e| {
                    matches!(
                        e.r#type(),
                        NSEventType::LeftMouseDown | NSEventType::LeftMouseDragged
                    )
                }) {
                    window.performWindowDragWithEvent(&e);
                    true
                } else {
                    false
                }
            }
            "theme.set" => unsafe {
                if !matches!(p["theme"].as_str(), Some("auto" | "light" | "dark")) {
                    false
                } else {
                    let name = match p["effective"].as_str() {
                        Some("dark") => NSAppearanceNameDarkAqua,
                        Some("light") => NSAppearanceNameAqua,
                        _ => return answer(reply, Err(error("denied"))),
                    };
                    super::overlay::set_theme(&s.canvas, p["effective"] == "dark");
                    app.setAppearance(NSAppearance::appearanceNamed(name).as_deref());
                    true
                }
            },
            "clipboard.write" => p["text"]
                .as_str()
                .is_some_and(|t| clipboard::copy(&NSPasteboard::generalPasteboard(), t.as_bytes())),
            _ => {
                let id = self.next();
                if method == "session.open" {
                    s.service
                        .answers
                        .begin(p["sessionId"].as_str().unwrap_or_default(), id);
                }
                if method == "terminal.attach" {
                    s.service.answers.revoke(None);
                    s.service.terminal.store(id, Ordering::Release);
                    super::overlay::detach(&s.canvas);
                }
                let image_start = method == "session.create"
                    && p["attachments"]
                        .as_array()
                        .is_some_and(|ids| !ids.is_empty());
                if image_start {
                    let Ok(client) = string(&p, "clientId", 128) else {
                        return answer(reply, Err(error("denied")));
                    };
                    if !s.service.first.arm(id, client) {
                        return answer(reply, Err(error("busy")));
                    }
                }
                let job = Job {
                    page: s.service.page.load(Ordering::Acquire),
                    id,
                    method: method.to_string(),
                    params: p,
                };
                let queued = if matches!(method, "attachments.add" | "attachments.discard") {
                    s.service.uploads.submit(job, None)
                } else if matches!(method, "draft.get" | "draft.set") {
                    s.service.drafts.submit(job)
                } else if method.starts_with("changes.") {
                    s.service.changes.submit(job)
                } else if method.starts_with("files.") || method == "complete.files" {
                    s.service.files.submit(job)
                } else {
                    s.service.jobs.try_send(job).is_ok()
                };
                if !queued {
                    if image_start {
                        s.service.first.take(id);
                    }
                    return answer(reply, Err(error("busy")));
                }
                s.pending.borrow_mut().insert(
                    id,
                    Pending {
                        init,
                        ending: method == "session.end",
                        reply: reply.copy(),
                    },
                );
                return;
            }
        };
        answer(
            reply,
            if ok {
                Ok(json!({}))
            } else {
                Err(error("denied"))
            },
        )
    }
    fn drain(&self, web: &WKWebView) {
        probe_frame!(span "bridge.drain");
        let s = self.ivars();
        while let Some(item) = s
            .service
            .drafts
            .poll()
            .or_else(|| s.service.output.try_recv().ok())
        {
            match item {
                Delivery::Window(page, id, target) => {
                    if page == s.service.page.load(Ordering::Acquire) {
                        let pending = s.pending.borrow_mut().remove(&id);
                        if let Some(p) = pending {
                            answer(
                                &p.reply,
                                target.and_then(|session| windows::open(self.mtm(), session)),
                            )
                        }
                    }
                }
                Delivery::Preferences(page, patch) => {
                    if page == s.service.page.load(Ordering::Acquire) {
                        windows::preferences(self, &patch)
                    }
                }
                Delivery::Attached(page, id, result) => {
                    if page != s.service.page.load(Ordering::Acquire) {
                        continue;
                    }
                    let pending = s.pending.borrow_mut().remove(&id);
                    if let Some(p) = pending {
                        let result = if s.service.terminal.load(Ordering::Acquire) == id {
                            result.and_then(|a| super::overlay::install(&s.canvas, a))
                        } else {
                            Err(error("binding_stale"))
                        };
                        answer(&p.reply, result);
                    }
                }
                Delivery::Revoked(page, id) => {
                    if page == s.service.page.load(Ordering::Acquire)
                        && s.service
                            .terminal
                            .compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok()
                    {
                        super::overlay::detach(&s.canvas)
                    }
                }
                Delivery::Changes(page, watch, data) => {
                    if page == s.service.page.load(Ordering::Acquire)
                        && watch == s.service.changes.active()
                    {
                        self.event("changes.changed", data)
                    }
                }
                Delivery::Events(page, watch, events) => {
                    if page == s.service.page.load(Ordering::Acquire)
                        && watch.is_none_or(|id| id == s.service.files.current_watch())
                    {
                        for e in &events {
                            if e["event"] == "agents.changed" {
                                self.sessions(&e["data"]["agents"])
                            } else if e["event"] == "session.patch"
                                && e["data"]["controls"].is_object()
                            {
                                self.enable_commands(None, Some(&e["data"]["controls"]))
                            }
                        }
                        self.batch(Value::Array(events))
                    }
                }
                Delivery::OriginalAsset(id, epoch, asset) => {
                    let task = s.tasks.borrow_mut().remove(&id);
                    if let Some(t) = task {
                        finish(&t, (epoch == s.service.originals.epoch()).then_some(asset))
                    }
                }
                Delivery::Original(page, id, epoch, result) => {
                    if page == s.service.page.load(Ordering::Acquire) {
                        let pending = s.pending.borrow_mut().remove(&id);
                        if let Some(p) = pending {
                            answer(
                                &p.reply,
                                if epoch == s.service.originals.epoch() {
                                    result
                                } else {
                                    Err(error("binding_stale"))
                                },
                            );
                        }
                    }
                }
                Delivery::Asset(id, asset) => {
                    let task = s.tasks.borrow_mut().remove(&id);
                    if let Some(t) = task {
                        finish(&t, asset)
                    }
                }
                Delivery::Reply(page, id, mut result) => {
                    if page != s.service.page.load(Ordering::Acquire) {
                        continue;
                    }
                    s.service.first.take(id);
                    let pending = s.pending.borrow_mut().remove(&id);
                    if let Some(p) = pending {
                        if p.init {
                            if let Ok(data) = &mut result {
                                data["capabilities"]["webPreview"] = true.into();
                                data["capabilities"]["windowPin"] = true.into();
                                data["capabilities"]["sessionWindow"] = true.into();
                                self.sessions(&data["agents"]);
                                self.enable_commands(Some(&data["capabilities"]), None);
                                data["window"] = web
                                    .window()
                                    .map_or_else(|| json!({}), |w| windows::state(&w));
                                if let Some(session) = &s.session {
                                    data["window"]["kind"] = "session".into();
                                    data["window"]["sessionId"] = session["id"].clone();
                                } else {
                                    data["window"]["kind"] = "main".into();
                                }
                            }
                        }
                        if let Ok(data) = &mut result {
                            if data.get("canSubmit").is_some() {
                                let observer = s
                                    .canvas
                                    .ivars()
                                    .0
                                    .borrow()
                                    .host
                                    .as_ref()
                                    .is_some_and(|h| h.pty.read_only);
                                if observer {
                                    data["canSubmit"] = false.into();
                                }
                                s.service.answers.opened(id, data, observer);
                            }
                            if data["controls"].is_object() {
                                self.enable_commands(None, Some(&data["controls"]))
                            }
                        }
                        if p.ending {
                            windows::flush_draft_events();
                            // The JS handback guard must still be installed when
                            // the append/rollback events run, not merely queued.
                            let complete =
                                RcBlock::new(move |_: *mut AnyObject, _: *mut NSError| {
                                    answer(&p.reply, result.clone());
                                });
                            // SAFETY: main-thread, constant script; no message
                            // text is interpolated. WK retains the reply block.
                            unsafe {
                                web.evaluateJavaScript_completionHandler(
                                    &NSString::from_str("void 0"),
                                    Some(&complete),
                                );
                            }
                            continue;
                        }
                        let ready = p.init && result.is_ok();
                        answer(&p.reply, result);
                        if ready {
                            super::metrics::mark("init_reply");
                            s.ready.set(true)
                        }
                    }
                }
            }
        }
    }
}
pub(super) fn visibility(canvas: &super::Canvas, on_screen: bool) {
    windows::visibility(canvas, on_screen)
}
const COMMANDS: &[(&str, &str, &str)] = &[
    ("新建会话", "n", "new"),
    ("添加文件夹", "o", "add-folder"),
    ("新建项目", "", "new-project"),
    ("新建分组", "", "new-tag"),
    ("从 Git 克隆", "", "clone-project"),
    ("搜索", "k", "search"),
    ("设置", ",", "settings"),
    ("切换侧栏", "b", "toggle-sidebar"),
    ("切换面板", "j", "toggle-panel"),
    ("查找文件", "p", "open-file"),
    ("命令面板", "p", "palette"),
    ("快捷键", "/", "shortcuts"),
    ("在聊天里查找", "f", "find"),
    ("后退", "[", "back"),
    ("前进", "]", "forward"),
    ("上一个会话", "\u{f700}", "previous-session"),
    ("下一个会话", "\u{f701}", "next-session"),
    ("重命名会话", "", "rename-session"),
    ("停止当前回答", ".", "stop"),
    ("添加附件", "u", "attach"),
    ("看改动", "g", "changes"),
    ("网页预览", "l", "web-preview"),
    ("在单独窗口打开", "o", "session-window"),
    ("窗口置顶", "", "pin-window"),
];
fn modifiers(command: &str) -> NSEventModifierFlags {
    use NSEventModifierFlags as Flags;
    Flags::Command
        | match command {
            "palette" | "changes" | "web-preview" | "session-window" => Flags::Shift,
            "previous-session" | "next-session" => Flags::Option,
            _ => Flags::empty(),
        }
}
fn menu(b: &Bridge) -> Retained<NSMenu> {
    let mtm = b.mtm();
    let bar = NSMenu::new(mtm);
    let sub = |name: &str| {
        let item = NSMenuItem::new(mtm);
        bar.addItem(&item);
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(name));
        item.setSubmenu(Some(&menu));
        menu
    };
    unsafe {
        let main = sub(env!("CFBundleDisplayName"));
        main.addItemWithTitle_action_keyEquivalent(
            &NSString::from_str(concat!("关于", env!("CFBundleDisplayName"))),
            Some(sel!(orderFrontStandardAboutPanel:)),
            &NSString::from_str(""),
        );
        for (i, (label, key, command)) in COMMANDS.iter().enumerate() {
            let item = main.addItemWithTitle_action_keyEquivalent(
                &NSString::from_str(label),
                Some(sel!(routeCommand:)),
                &NSString::from_str(key),
            );
            item.setTarget(Some(b));
            item.setTag(i as isize);
            item.setKeyEquivalentModifierMask(modifiers(command));
            b.ivars().commands.borrow_mut().push(item);
        }
        main.addItemWithTitle_action_keyEquivalent(
            &NSString::from_str("关闭窗口"),
            Some(sel!(performClose:)),
            &NSString::from_str("w"),
        );
        main.addItemWithTitle_action_keyEquivalent(
            &NSString::from_str("退出"),
            Some(sel!(terminate:)),
            &NSString::from_str("q"),
        );
        let edit = sub("编辑");
        for (name, key, action) in [
            ("撤销", "z", sel!(undo:)),
            ("剪切", "x", sel!(cut:)),
            ("复制", "c", sel!(copy:)),
            ("粘贴", "v", sel!(paste:)),
            ("全选", "a", sel!(selectAll:)),
        ] {
            edit.addItemWithTitle_action_keyEquivalent(
                &NSString::from_str(name),
                Some(action),
                &NSString::from_str(key),
            );
        }
    }
    b.enable_commands(None, None);
    let running = NSMenuItem::new(mtm);
    running.setSubmenu(Some(&b.ivars().sessions));
    bar.addItem(&running);
    bar
}
pub(super) fn install(
    window: &NSWindow,
    root: &NSView,
    canvas: &super::Canvas,
    service: Service,
    session: Option<Value>,
) -> super::Result<()> {
    let mtm = root.mtm();
    let b = Bridge::alloc(mtm).set_ivars(State {
        canvas: canvas.retain(),
        session,
        preview: Default::default(),
        service,
        sessions: NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("运行中")),
        commands: RefCell::default(),
        menu_caps: RefCell::default(),
        serial: Cell::new(0),
        ready: Cell::new(false),
        pending: RefCell::default(),
        tasks: RefCell::default(),
    });
    let url = NSURL::URLWithString(&NSString::from_str(INDEX)).ok_or("invalid URL")?;
    unsafe {
        let b: Retained<Bridge> = objc2::msg_send![super(b), init];
        let config = configuration(mtm);
        config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        for scheme in ["app-ui", "app-file"] {
            config.setURLSchemeHandler_forURLScheme(
                Some(ProtocolObject::from_ref(&*b)),
                &NSString::from_str(scheme),
            );
        }
        config
            .userContentController()
            .addScriptMessageHandlerWithReply_contentWorld_name(
                ProtocolObject::from_ref(&*b),
                &WKContentWorld::pageWorld(mtm),
                &NSString::from_str("host"),
            );
        // SAFETY: the factory returns a retained WKWebView subclass and uses
        // this window's fresh configuration only.
        let web = Retained::from_raw(muyun_sidebar_create(
            root.bounds(),
            Retained::as_ptr(&config),
        ))
        .ok_or("sidebar view")?;
        web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*b)));
        web.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        root.addSubview(&web);
        window.makeFirstResponder(Some(&web));
        super::catalog::notify::install();
        windows::register(window, b, web.clone());
        web.loadRequest(&NSURLRequest::requestWithURL(&url));
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_shortcuts_do_not_shadow_each_other_or_editing() {
        let mut keys = std::collections::HashSet::new();
        for (_, key, id) in COMMANDS {
            if !key.is_empty() {
                assert!(keys.insert((key, modifiers(id).bits())));
                assert!(!matches!(*key, "c" | "v" | "w" | "z" | "x" | "q" | "a"))
            }
        }
        assert_eq!(
            modifiers("palette"),
            NSEventModifierFlags::Command | NSEventModifierFlags::Shift
        );
        assert_eq!(
            modifiers("previous-session"),
            NSEventModifierFlags::Command | NSEventModifierFlags::Option
        );
    }
    #[test]
    fn only_main_frame_with_exact_app_origin_can_call() {
        assert!(trusted(true, "app-ui", "ui", 0, INDEX, INDEX));
        assert!(!trusted(false, "app-ui", "ui", 0, INDEX, INDEX));
        assert!(!trusted(true, "app-ui", "ui", 0, "about:srcdoc", INDEX));
        assert!(!trusted(true, "https", "ui", 0, INDEX, INDEX));
        assert!(!trusted(true, "app-ui", "ui", 1, INDEX, INDEX));
        assert!(!trusted(true, "app-ui", "evil", 0, INDEX, INDEX));
    }
}
