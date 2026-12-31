use super::*;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSAttributedString, NSRange};
use std::collections::HashSet;

pub const NONE: NSRange = NSRange {
    location: isize::MAX as usize,
    length: 0,
};
#[derive(Default)]
pub struct Text {
    pub marked: String,
    pub selection: Option<NSRange>,
    pub pending: Option<(u16, String, Vec<u8>, bool)>,
    pub suppress: HashSet<u16>,
}
impl Text {
    pub fn mark(&mut self, s: String, range: NSRange) {
        let len = s.encode_utf16().count();
        let start = range.location.min(len);
        self.selection = Some(NSRange::new(start, range.length.min(len - start)));
        self.marked = s;
        if let Some(p) = &mut self.pending {
            p.3 = true;
        }
    }
    pub fn clear(&mut self) {
        self.marked.clear();
        self.selection = None;
    }
    pub fn commit(&mut self, s: String) -> Vec<u8> {
        self.clear();
        if let Some((code, plain, encoded, was_marked)) = self.pending.take() {
            if !was_marked && plain == s {
                self.suppress.remove(&code);
                return encoded;
            }
        }
        s.into_bytes()
    }
}
pub fn value(o: &AnyObject) -> String {
    if let Some(s) = o.downcast_ref::<NSString>() {
        s.to_string()
    } else if let Some(s) = o.downcast_ref::<NSAttributedString>() {
        s.string().to_string()
    } else {
        String::new()
    }
}
impl Canvas {
    pub(super) fn cursor_rect(&self) -> NSRect {
        let b = self.bounds();
        let pos = self
            .ivars()
            .0
            .borrow()
            .host
            .as_ref()
            .and_then(|h| h.grid.cursor.viewport);
        let (x, y) = pos.map_or((0, 0), |p| (p.x, p.y));
        rect(x as f64 * W, row_rect(b, y as usize).origin.y, W, H)
    }
    pub(super) fn insert(&self, o: &AnyObject) {
        let (bytes, marked) = {
            let mut s = self.ivars().0.borrow_mut();
            let marked = !s.text.marked.is_empty();
            (s.text.commit(value(o)), marked)
        };
        self.send_bytes(bytes);
        // Ordinary keystrokes have no local echo. Only removing an IME
        // preedit changes pixels before the PTY response arrives.
        if marked {
            self.setNeedsDisplay(true);
        }
    }
    pub(super) fn mark(&self, o: &AnyObject, r: NSRange) {
        self.ivars().0.borrow_mut().text.mark(value(o), r);
        self.setNeedsDisplay(true);
    }
    pub(super) fn clear_mark(&self) {
        let mut s = self.ivars().0.borrow_mut();
        let marked = !s.text.marked.is_empty();
        s.text.clear();
        drop(s);
        if marked {
            self.setNeedsDisplay(true);
        }
    }
    pub(super) fn ime_key(&self, e: &NSEvent) -> Result<bool> {
        let flags = e.modifierFlags();
        let marked = !self.ivars().0.borrow().text.marked.is_empty();
        let chars = e.characters().map(|s| s.to_string()).unwrap_or_default();
        if !marked
            && (flags.intersects(
                NSEventModifierFlags::Command
                    | NSEventModifierFlags::Control
                    | NSEventModifierFlags::Option,
            ) || chars.is_empty()
                || chars
                    .chars()
                    .any(|c| c.is_control() || (0xf700..=0xf8ff).contains(&(c as u32))))
        {
            return Ok(false);
        }
        let Some(ctx) = self.inputContext() else {
            return Ok(false);
        };
        let code = e.keyCode();
        let bytes = self.encoded_key(e, false)?;
        {
            let mut st = self.ivars().0.borrow_mut();
            st.text.suppress.insert(code);
            st.text.pending = Some((code, chars, bytes, marked));
        }
        // AppKit calls marked/insert/command synchronously. Do not hold the state borrow here.
        let handled = ctx.handleEvent(e);
        let mut st = self.ivars().0.borrow_mut();
        st.text.pending.take();
        if !handled {
            st.text.suppress.remove(&code);
        }
        Ok(handled)
    }
    pub(super) fn command(&self) {
        let marked = !self.ivars().0.borrow().text.marked.is_empty();
        let next = {
            let mut st = self.ivars().0.borrow_mut();
            st.text
                .pending
                .take()
                .and_then(|(code, _, bytes, was_marked)| {
                    if was_marked {
                        st.text.clear();
                        None
                    } else {
                        st.text.suppress.remove(&code);
                        Some(bytes)
                    }
                })
        };
        if let Some(bytes) = next {
            self.send_bytes(bytes);
        }
        if marked {
            self.setNeedsDisplay(true);
        }
    }
}
pub fn attributes() -> Retained<NSArray<NSString>> {
    NSArray::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn marked_utf16_is_local_and_commit_is_once() {
        let mut t = Text::default();
        t.mark("拼😀".into(), NSRange::new(1, 10));
        assert_eq!(t.selection, Some(NSRange::new(1, 2)));
        t.pending = Some((36, "\r".into(), vec![13], true));
        assert_eq!(t.commit("拼音".into()), "拼音".as_bytes());
        assert!(t.marked.is_empty());
        t.mark("取消".into(), NSRange::new(0, 0));
        t.clear();
        assert!(t.selection.is_none());
    }
    #[test]
    fn plain_insert_preserves_negotiated_bytes() {
        let mut t = Text {
            pending: Some((0, "a".into(), vec![23], false)),
            ..Text::default()
        };
        assert_eq!(t.commit("a".into()), vec![23]);
    }
}
