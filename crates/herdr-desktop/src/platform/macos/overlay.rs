//! An independently positioned child NSView; the browser owns the surrounding
//! controls. The only authority to attach comes from a fresh reader response.
use super::service::{error, string, Job, Response};
use super::*;
use serde_json::{json, Value};
use std::sync::atomic::AtomicU64;
mod lease;
pub(super) use lease::Lease;
pub struct Attached {
    lease: Lease,
    pub session: String,
    pub binding: Value,
    pty: Pty,
    first: Vec<u8>,
    size: PtySize,
    area: NSRect,
}
pub(super) fn area(p: &Value) -> std::result::Result<NSRect, Value> {
    let number = |k: &str, min: f64| {
        p["rect"][k]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= min && *v <= 32768.)
            .ok_or_else(|| error("denied"))
    };
    Ok(rect(
        number("x", -1.)?.max(0.),
        number("y", -1.)?.max(0.),
        number("width", 1.)?,
        number("height", 1.)?,
    ))
}
pub fn attach(
    catalog: &mut catalog::Catalog,
    job: &Job,
    wanted: &AtomicU64,
) -> std::result::Result<Attached, Value> {
    let session = string(&job.params, "sessionId", 256)?.to_string();
    let area = area(&job.params)?;
    let size = size(area, 1.);
    if wanted.load(Ordering::Acquire) != job.id {
        return Err(error("binding_stale"));
    }
    let (launch, binding) = catalog.terminal(&session)?;
    if wanted.load(Ordering::Acquire) != job.id {
        return Err(error("binding_stale"));
    }
    let id = string(&binding, "terminal_id", 256)?;
    let lease = Lease::claim(&session, id)?;
    let start = |read_only| -> Result<_> {
        let pty = Pty::open(&launch, id, size, wake, read_only)?;
        let first = pty.first()?;
        Ok((pty, first))
    };
    let (pty, first) = match start(false) {
        Ok(pair) => pair,
        Err(_) if wanted.load(Ordering::Acquire) == job.id => {
            if catalog.terminal(&session)?.1 != binding {
                return Err(error("binding_stale"));
            }
            start(true).map_err(|_| error("unavailable"))?
        }
        Err(_) => return Err(error("binding_stale")),
    };
    Ok(Attached {
        lease,
        session,
        binding,
        area,
        size,
        first,
        pty,
    })
}
fn with(v: &Canvas, f: impl FnOnce(&Canvas) -> Result<()>) -> Response {
    f(v).map_err(|_| error("unavailable"))?;
    Ok(json!({}))
}
pub(super) fn install(v: &Canvas, a: Attached) -> Response {
    with(v, |v| {
        let mut grid = Grid::new(a.size.cols, a.size.rows)?;
        grid.terminal.write(&a.first);
        grid.refresh()?;
        {
            let mut s = v.ivars().0.borrow_mut();
            s.host = Some(Host {
                _lease: a.lease,
                grid,
                pty: a.pty,
                size: a.size,
            });
            s.details.clear();
            s.area = Some(a.area);
            s.defer_resize = false;
        }
        v.position()?;
        v.apply_theme();
        v.visible(true);
        wake();
        Ok(())
    })?;
    Ok(json!({"mode":"native"}))
}
pub(super) fn update(v: &Canvas, params: &Value) -> Response {
    let r = if params.get("rect").is_some() {
        Some(area(params)?)
    } else {
        None
    };
    let show = params
        .get("visible")
        .map(|v| v.as_bool().ok_or_else(|| error("denied")))
        .transpose()?;
    with(v, |v| {
        if v.ivars().0.borrow().area.is_none() {
            return Ok(());
        }
        if r.is_some() {
            {
                let mut s = v.ivars().0.borrow_mut();
                s.area = r;
                s.defer_resize = params["deferResize"].as_bool().unwrap_or(false);
            }
            v.position()?
        }
        if let Some(visible) = show {
            v.visible(visible)
        }
        Ok(())
    })
}
pub(super) fn detach(v: &Canvas) {
    let _ = with(v, |v| {
        if v.ivars().0.borrow().area.is_some() {
            v.visible(false)
        }
        let mut s = v.ivars().0.borrow_mut();
        s.host = None;
        s.motion.cancel();
        s.scroll = [0.; 2];
        s.area = None;
        s.details.clear();
        s.text = Default::default();
        s.selection = None;
        Ok(())
    });
}
pub(super) fn set_theme(v: &Canvas, dark: bool) {
    let _ = with(v, |v| {
        v.ivars().0.borrow_mut().dark = dark;
        v.apply_theme();
        Ok(())
    });
}
fn theme(dark: bool) -> &'static paint::theme::Theme {
    if dark {
        &paint::theme::DARK
    } else {
        &paint::theme::LIGHT
    }
}
impl Canvas {
    fn visible(&self, show: bool) {
        if !show {
            self.finish_resize();
            self.settle_scroll();
        }
        self.setHidden(!show);
        if show {
            if let Some(w) = self.window() {
                w.makeFirstResponder(Some(self));
            }
            self.setNeedsDisplay(true);
        } else {
            self.focus(false);
            web::focus_page(self)
        }
    }
    pub(super) fn apply_theme(&self) {
        let mut s = self.ivars().0.borrow_mut();
        let dark = s.dark;
        if let Some(h) = &mut s.host {
            h.grid.terminal.write(&theme(dark).sequence());
            let _ = h.grid.refresh();
            self.setNeedsDisplay(true)
        }
    }
    pub(super) fn finish_resize(&self) {
        let pending = std::mem::take(&mut self.ivars().0.borrow_mut().defer_resize);
        if pending {
            if let Err(e) = self.position() {
                self.fail(e.to_string());
            }
        }
    }
    pub(super) fn position(&self) -> Result<()> {
        self.settle_scroll();
        probe_frame!(span "canvas.position");
        // AppKit can reposition us on screen/occlusion/size changes between
        // two deferred updates. A native callback is not a grip release.
        let (area, zoom, defer_resize) = {
            let s = self.ivars().0.borrow();
            (s.area, s.zoom, s.defer_resize)
        };
        let (Some(r), Some(parent)) = (area, unsafe { self.superview() }) else {
            return Ok(());
        };
        let bounds = parent.bounds();
        let width = r.size.width.min(bounds.size.width - r.origin.x).max(1.);
        let height = r.size.height.min(bounds.size.height - r.origin.y).max(1.);
        self.setFrame(rect(
            r.origin.x,
            bounds.size.height - r.origin.y - height,
            width,
            height,
        ));
        self.setBoundsSize(NSSize::new(width / zoom, height / zoom));
        // During a divider drag clip the existing viewport, without resizing
        // the PTY or rewrapping output on every intermediate column.
        if !defer_resize {
            self.resize_host()?;
        }
        self.setNeedsDisplay(true);
        Ok(())
    }
    pub(super) fn zoom_by(&self, delta: f64) {
        {
            let mut s = self.ivars().0.borrow_mut();
            s.zoom = if delta == 0. {
                1.
            } else {
                (s.zoom + delta).clamp(0.7, 2.5)
            };
        }
        let _ = self.position();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_unbounded_or_empty_terminal_geometry() {
        for width in [0, -1, 32769] {
            assert!(area(&json!({"rect":{"x":4,"y":2,"width":width,"height":40}})).is_err())
        }
        let r = area(&json!({"rect":{"x":4,"y":2,"width":900,"height":380}})).unwrap();
        assert_eq!(size(r, 2.).cols, 112);
        assert_eq!(size(r, 2.).rows, 19);
        let zoomed = size(rect(0., 0., 900. / 1.25, 380. / 1.25), 2. * 1.25);
        assert_eq!((zoomed.cols, zoomed.rows), (90, 15));
        assert_eq!(
            (
                zoomed.pixel_width / zoomed.cols,
                zoomed.pixel_height / zoomed.rows
            ),
            (20, 50)
        )
    }
}
