//! All windows share one notification ledger. State changes are observed only
//! after authoritative reader snapshots, never from arbitrary page messages.
use super::{super::service::Delivery, *};
use objc2::rc::Retained;
use objc2_foundation::NSString;
use std::{
    ffi::{c_char, CString},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
        Arc, LazyLock, Mutex, Weak,
    },
};

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {
    fn muyun_notify_install();
    fn muyun_notify_settings();
    fn muyun_notify_permission(enable: bool) -> i32;
    fn muyun_notify_send(id: *const c_char, title: *const c_char, subtitle: *const c_char);
    fn muyun_notify_take() -> *mut NSString;
    fn muyun_badge(count: usize);
}
pub fn install() {
    // SAFETY: invoked from AppKit initialization on the main thread.
    unsafe { muyun_notify_install() }
}
#[derive(Default)]
struct Ledger {
    viewers: HashMap<usize, (Weak<AtomicBool>, String)>,
    sent: HashMap<String, Instant>,
    badge: Option<usize>,
}
static APP: LazyLock<Mutex<Ledger>> = LazyLock::new(Default::default);
impl Ledger {
    fn allow(&mut self, id: &str, now: Instant) -> bool {
        self.viewers.retain(|_, (a, _)| a.strong_count() > 0);
        self.sent
            .retain(|_, t| now.saturating_duration_since(*t) < Duration::from_secs(30));
        if self.sent.contains_key(id) {
            return false;
        }
        // Record transitions even while looking at them: switching windows
        // must not turn the same completion into a fresh notification.
        self.sent.insert(id.into(), now);
        !self
            .viewers
            .values()
            .any(|(focus, s)| s == id && focus.upgrade().is_some_and(|v| v.load(Ordering::Acquire)))
    }
}
fn badge(marks: &Value, agents: &[Value]) -> usize {
    let mut ids = HashSet::new();
    for (id, m) in marks.as_object().into_iter().flatten() {
        if m["unread"] == true && m["hidden"] != true {
            ids.insert(id.as_str());
        }
    }
    for row in agents.iter().filter(|a| a["state"] == "waiting") {
        if let Some(id) = row["id"].as_str() {
            ids.insert(id);
        }
    }
    ids.len()
}
fn message(row: &Value, tree: &Value, include_title: bool) -> (String, String) {
    let project = tree["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["id"] == row["projectId"])
        .and_then(|p| p["name"].as_str())
        .unwrap_or("项目");
    let label = if row["state"] == "waiting" {
        "等你确认"
    } else {
        "已完成"
    };
    let summary = format!(
        "{} · {} {}",
        project,
        row["source"].as_str().unwrap_or("Agent"),
        label
    );
    let title = if include_title {
        row["title"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(100)
            .collect()
    } else {
        String::new()
    };
    (summary, title)
}
fn settings(launch: &Launch, job: &Job) -> Response {
    if job.method == "notify.openSettings" {
        // SAFETY: the native side dispatches a fixed settings URL to AppKit.
        unsafe { muyun_notify_settings() };
        return Ok(json!({}));
    }
    let change = job.method == "notify.set";
    let keys = ["waiting", "done", "title", "badge"];
    let patch = controls::fields(&job.params, &keys);
    if change
        && !patch
            .as_object()
            .is_some_and(|p| !p.is_empty() && p.values().all(Value::is_boolean))
    {
        return Err(error("denied"));
    }
    let enable = change && (patch["done"] == true || patch["waiting"] == true);
    // SAFETY: runs only on a settings worker; asks only when still undecided.
    let permission = match unsafe { muyun_notify_permission(enable) } {
        0 => "undecided",
        1 => "granted",
        2 => "denied",
        _ => return Err(error("unavailable")),
    };
    let saved = if change {
        local::change(launch, |v| {
            for key in keys {
                if let Some(value) = patch.get(key) {
                    v["notify"][key] = value.clone();
                }
            }
            Ok(v["notify"].clone())
        })?
    } else {
        local::get(launch)?["notify"].clone()
    };
    let mut out = json!({"permission":permission});
    for key in keys {
        out[key] = (saved[key] == true).into();
    }
    Ok(out)
}
#[derive(Default)]
pub struct Notifications {
    previous: HashMap<String, String>,
    busy: Arc<AtomicBool>,
    dirty: Arc<AtomicBool>,
    refresh: Option<Instant>,
}
impl Notifications {
    pub fn request(&self, catalog: &Catalog, job: Job, out: SyncSender<Delivery>) {
        let launch = catalog.launch.clone();
        let busy = self.busy.clone();
        let dirty = self.dirty.clone();
        if busy.swap(true, Ordering::AcqRel) {
            let _ = out.send(Delivery::Reply(job.page, job.id, Err(error("busy"))));
            super::super::wake();
            return;
        }
        std::thread::spawn(move || {
            let result = launch
                .ok_or_else(|| error("unavailable"))
                .and_then(|l| settings(&l, &job));
            busy.store(false, Ordering::Release);
            dirty.store(true, Ordering::Release);
            let _ = out.send(Delivery::Reply(job.page, job.id, result));
            super::super::wake();
        });
    }
    pub fn tick(&mut self, c: &mut Catalog, active: &Arc<AtomicBool>, terminal: Option<&str>) {
        let now = Instant::now();
        let visible = terminal
            .or_else(|| c.view.as_ref().map(|v| v.id.as_str()))
            .unwrap_or("");
        let key = Arc::as_ptr(active) as usize;
        if let Ok(mut app) = APP.lock() {
            let entry = app
                .viewers
                .entry(key)
                .or_insert_with(|| (Arc::downgrade(active), String::new()));
            if entry.1 != visible {
                entry.1 = visible.into()
            }
        }
        if c.page == 0 {
            return;
        }
        let due = self.refresh.is_none_or(|t| now >= t);
        if due {
            self.refresh = Some(now + Duration::from_secs(2));
            // SAFETY: consumes the delegate's retained copy, or nil. It contains
            // only a session ID; never accept notification-supplied metadata.
            if let Some(id) =
                unsafe { Retained::from_raw(muyun_notify_take()) }.map(|v| v.to_string())
            {
                if let Some(row) = c.live.agents.iter().find(|v| v["id"] == id) {
                    c.events.push(json!({"event":"app.command","data":{"command":"open-session","session":row}}))
                } else {
                    c.events.push(
                        json!({"event":"app.command","data":{"command":"open-session","id":id}}),
                    )
                }
            }
        }
        if !due
            && !self.dirty.swap(false, Ordering::AcqRel)
            && !c
                .events
                .iter()
                .any(|e| e["event"] == "agents.changed" || e["event"] == "history.changed")
        {
            return;
        }
        let Some(mut data) = c.launch.as_ref().and_then(|l| local::get(l).ok()) else {
            return;
        };
        let mut unread = vec![];
        let mut next = HashMap::new();
        for row in &c.live.agents {
            let (Some(id), Some(state)) = (row["id"].as_str(), row["state"].as_str()) else {
                continue;
            };
            if row["provisional"] == true {
                continue;
            }
            next.insert(id.to_owned(), state.to_owned());
            if !matches!(state, "waiting" | "done")
                || self.previous.get(id).is_none_or(|old| old == state)
            {
                continue;
            }
            if !APP.lock().is_ok_and(|mut app| app.allow(id, now)) {
                continue;
            }
            unread.push(id.to_owned());
            if data["notify"][state] == true {
                let (title, subtitle) = message(row, &c.tree, data["notify"]["title"] == true);
                if let (Ok(id), Ok(title), Ok(subtitle)) = (
                    CString::new(id),
                    CString::new(title),
                    CString::new(subtitle),
                ) {
                    // SAFETY: the callee copies all three NUL-terminated strings synchronously.
                    unsafe { muyun_notify_send(id.as_ptr(), title.as_ptr(), subtitle.as_ptr()) }
                }
            }
        }
        self.previous = next;
        if !unread.is_empty() {
            let job = Job {
                page: c.page,
                id: 0,
                method: "session.markMany".into(),
                params: json!({"sessionIds":unread,"unread":true}),
            };
            if c.mark(&job).is_ok() {
                for id in unread {
                    data["marks"][id]["unread"] = true.into();
                }
            }
        }
        let count = if data["notify"]["badge"] == true {
            badge(&data["marks"], &c.live.agents)
        } else {
            0
        };
        if let Ok(mut app) = APP.lock() {
            if app.badge.replace(count) != Some(count) {
                // SAFETY: native code dispatches a scalar count to the main queue.
                unsafe { muyun_badge(count) }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn active_window_and_repeated_completion_are_silent() {
        let mut app = Ledger::default();
        let active = Arc::new(AtomicBool::new(true));
        let background = Arc::new(AtomicBool::new(false));
        app.viewers
            .insert(2, (Arc::downgrade(&background), "s".into()));
        app.viewers.insert(1, (Arc::downgrade(&active), "s".into()));
        let now = Instant::now();
        assert!(!app.allow("s", now));
        active.store(false, Ordering::Release);
        assert!(!app.allow("s", now));
        assert!(app.allow("b", now));
        assert!(!app.allow("b", now));
        background.store(true, Ordering::Release);
        assert!(!app.allow("s", now + Duration::from_secs(31)));
        drop(background);
        assert!(app.allow("s", now + Duration::from_secs(62)));
    }
    #[test]
    fn messages_exclude_body_and_badge_counts_each_session_once() {
        let row = json!({"id":"a","source":"pi","state":"waiting","title":"optional","body":"secret","command":"never"});
        assert_eq!(
            message(&row, &Value::Null, false),
            ("项目 · pi 等你确认".into(), String::new())
        );
        assert_eq!(message(&row, &Value::Null, true).1, "optional");
        assert_eq!(
            badge(&json!({"a":{"unread":true},"b":{"unread":true}}), &[row]),
            2
        );
    }
}
