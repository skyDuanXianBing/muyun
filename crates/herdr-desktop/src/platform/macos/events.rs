use super::*;
use std::time::{Duration, Instant};
impl Canvas {
    pub(super) fn allow_copy(&self) {
        self.ivars().0.borrow_mut().copy_until = Some(Instant::now() + Duration::from_secs(1));
    }
    pub(super) fn send_bytes(&self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let result = self
            .ivars()
            .0
            .borrow()
            .host
            .as_ref()
            .map(|h| h.pty.send(&bytes));
        if let Some(Err(e)) = result {
            self.hint(&format!("Input not sent: {e}"));
        }
    }
    fn hint(&self, message: &str) {
        if let Some(w) = self.window() {
            w.setTitle(&NSString::from_str(&format!(
                "{} — {message}",
                env!("CFBundleDisplayName")
            )));
        }
    }
    pub(super) fn shortcut(&self, e: &NSEvent) -> bool {
        let f = e.modifierFlags();
        if f.contains(NSEventModifierFlags::Command) {
            match e.keyCode() {
                24 | 27 | 29 => {
                    self.zoom_by(match e.keyCode() {
                        // One point per column, including exact 125% at two steps.
                        24 => 1. / W,
                        27 => -1. / W,
                        _ => 0.,
                    });
                    return true;
                }
                8 => {
                    let s = self.ivars().0.borrow();
                    if let (Some((a, z)), Some(h)) = (s.selection, s.host.as_ref()) {
                        let value = h.grid.selected(a, z);
                        clipboard::copy(&NSPasteboard::generalPasteboard(), value.as_bytes());
                    }
                    return true;
                }
                _ => (),
            }
        }
        if e.keyCode() == 8
            && f.intersects(NSEventModifierFlags::Control | NSEventModifierFlags::Command)
        {
            self.allow_copy(); // OSC 52 after a deliberate copy gesture
        }
        if e.keyCode() != 9 || !f.contains(NSEventModifierFlags::Command) {
            return false;
        }
        if f.contains(NSEventModifierFlags::Shift) {
            // Explicit target-tool action; never send image bytes or run a command.
            let bytes = (|| -> Result<Vec<u8>> {
                let mut s = self.ivars().0.borrow_mut();
                let Some(h) = s.host.as_mut() else {
                    return Ok(vec![]);
                };
                let mut k = KeyEvent::new()?;
                k.set_action(ffi::GhosttyKeyAction_GHOSTTY_KEY_ACTION_PRESS);
                k.set_key(ffi::GhosttyKey_GHOSTTY_KEY_V);
                k.set_mods(ghostty_vt::MOD_CTRL);
                k.set_unshifted_codepoint('v' as u32);
                h.grid.keys.set_from_terminal(&h.grid.terminal);
                Ok(h.grid.keys.encode(&k)?)
            })();
            match bytes {
                Ok(b) => self.send_bytes(b),
                Err(e) => self.hint(&e.to_string()),
            }
        } else {
            let bracketed = self.ivars().0.borrow().host.as_ref().is_some_and(|h| {
                h.grid.terminal.mode_get(ghostty_vt::MODE_BRACKETED_PASTE) == Ok(true)
            });
            match clipboard::paste(&NSPasteboard::generalPasteboard(), bracketed) {
                clipboard::Paste::Bytes(b) => self.send_bytes(b),
                clipboard::Paste::Notice(m) => self.hint(m),
            }
        }
        true
    }
    pub(super) fn focus(&self, gained: bool) {
        if !gained {
            if let Some(ctx) = self.inputContext() {
                ctx.discardMarkedText();
            }
            let mut s = self.ivars().0.borrow_mut();
            s.text.clear();
            s.text.suppress.clear();
            s.scroll = [0.; 2];
            if s.motion.cancel() {
                self.setNeedsDisplay(true)
            }
            s.copy_until = None;
        }
        if self
            .ivars()
            .0
            .borrow()
            .host
            .as_ref()
            .is_some_and(|h| h.grid.terminal.mode_get(ghostty_vt::MODE_FOCUS_EVENT) == Ok(true))
        {
            if let Ok(b) = ghostty_vt::encode_focus(if gained {
                ghostty_vt::FocusEvent::Gained
            } else {
                ghostty_vt::FocusEvent::Lost
            }) {
                self.send_bytes(b);
            }
        }
    }
    pub(super) fn wheel_event(&self, e: &NSEvent) {
        let precise = e.hasPreciseScrollingDeltas();
        let mut s = self.ivars().0.borrow_mut();
        let mut steps = [0; 2];
        for (axis, (delta, cell)) in [(e.scrollingDeltaY(), H), (e.scrollingDeltaX(), W)]
            .into_iter()
            .enumerate()
        {
            s.scroll[axis] += if precise {
                delta / (cell * s.zoom)
            } else {
                delta
            };
            let count = s.scroll[axis].trunc();
            s.scroll[axis] -= count;
            steps[axis] = count.clamp(-16., 16.) as i32;
        }
        let dy = e.scrollingDeltaY() / s.zoom;
        let ended = (e.phase() | e.momentumPhase())
            .intersects(NSEventPhase::Ended | NSEventPhase::Cancelled);
        let changed = if precise
            && !ended
            && s.selection.is_none()
            && s.text.marked.is_empty()
            && s.host.as_ref().is_some_and(|h| !h.pty.read_only)
        {
            s.motion.step(dy, steps[0], Instant::now())
        } else {
            s.motion.cancel()
        };
        drop(s);
        if changed {
            self.setNeedsDisplay(true)
        }
        for (n, plus, minus) in [(steps[0], 4, 5), (steps[1], 6, 7)] {
            for _ in 0..n.unsigned_abs() {
                self.mouse(e, 0, if n > 0 { plus } else { minus });
            }
        }
    }
}
