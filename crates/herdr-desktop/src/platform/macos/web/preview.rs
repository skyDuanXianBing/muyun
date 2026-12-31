//! AppKit-thread-only bridge to one isolated loopback view per shell window.
use super::*;
unsafe extern "C" {
    fn muyun_preview_allowed(value: *const NSString) -> bool;
    fn muyun_preview_new(
        owner: *const WKWebView,
        config: *const WKWebViewConfiguration,
    ) -> *mut NSObject;
    fn muyun_preview_open(view: *const NSObject, url: *const NSString);
    fn muyun_preview_frame(view: *const NSObject, frame: NSRect);
    fn muyun_preview_visible(view: *const NSObject, visible: bool);
    fn muyun_preview_go(view: *const NSObject, action: i32);
    fn muyun_preview_close(view: *const NSObject);
}
#[derive(Default)]
pub(super) struct Preview(RefCell<Option<Retained<NSObject>>>);
fn address(p: &Value) -> Result<Retained<NSString>, Value> {
    let url = p["url"]
        .as_str()
        .filter(|s| {
            !s.is_empty() && s.len() <= 8192 && !s.chars().any(|c| c.is_control() || c == '\\')
        })
        .ok_or_else(|| error("url_not_allowed"))?;
    let url = NSString::from_str(url);
    // SAFETY: Foundation reads this retained string synchronously.
    if unsafe { muyun_preview_allowed(Retained::as_ptr(&url)) } {
        Ok(url)
    } else {
        Err(error("url_not_allowed"))
    }
}
impl Preview {
    pub(super) fn close(&self) {
        if let Some(view) = self.0.take() {
            // SAFETY: this is the owning reference returned by muyun_preview_new.
            unsafe { muyun_preview_close(Retained::as_ptr(&view)) }
        }
    }
    pub(super) fn request(&self, owner: &WKWebView, method: &str, p: &Value) -> Response {
        if method == "web.close" {
            self.close();
            return Ok(json!({}));
        }
        let rect = if method == "web.open" || p.get("rect").is_some() {
            Some(super::super::overlay::area(p)?)
        } else {
            None
        };
        let visible = p
            .get("visible")
            .map(|v| v.as_bool().ok_or_else(|| error("denied")))
            .transpose()?;
        let mut slot = self.0.borrow_mut();
        // SAFETY: only called on the AppKit thread for an authenticated main
        // frame. Native calls retain the new controller, never the borrowed
        // Rust arguments; an existing one lives until after the call returns.
        unsafe {
            let url = if method == "web.open" {
                Some(address(p)?)
            } else {
                None
            };
            if url.is_some() && slot.is_none() {
                let config = configuration(owner.mtm());
                *slot = Retained::from_raw(muyun_preview_new(owner, Retained::as_ptr(&config)));
            }
            let Some(view) = slot.as_ref() else {
                return if method == "web.update" {
                    Ok(json!({}))
                } else {
                    Err(error("unavailable"))
                };
            };
            let view = Retained::as_ptr(view);
            if let Some(url) = url {
                muyun_preview_open(view, Retained::as_ptr(&url))
            }
            if let Some(area) = rect {
                muyun_preview_frame(view, area)
            }
            if let Some(show) = visible.or((method == "web.open").then_some(true)) {
                muyun_preview_visible(view, show)
            }
            if method == "web.go" {
                let action = match p["action"].as_str() {
                    Some("back") => 0,
                    Some("forward") => 1,
                    Some("reload") => 2,
                    Some("stop") => 3,
                    _ => return Err(error("unsupported")),
                };
                muyun_preview_go(view, action);
            }
        }
        Ok(json!({}))
    }
}
#[test]
fn accepts_only_literal_http_loopback_without_credentials() {
    for url in [
        "http://localhost",
        "http://127.0.0.1:9000/a",
        "https://[::1]:4443/?query=1",
    ] {
        assert!(address(&json!({"url":url})).is_ok(), "{url}")
    }
    for url in [
        "file:///tmp/a",
        "app-ui://ui/",
        "javascript:alert(1)",
        "https://localhost.example.org",
        "http://localhost@host/",
        "http://x:y@localhost",
        "http://127.1",
        "http://2130706433",
        "http://127.0.0.1:65536",
        "http://%6cocalhost/",
        "http://localhost\\@remote",
        "https://[::ffff:127.0.0.1]/",
    ] {
        assert!(address(&json!({"url":url})).is_err(), "{url}")
    }
}
