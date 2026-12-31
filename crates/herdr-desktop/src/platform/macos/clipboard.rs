use objc2_app_kit::{
    NSPasteboard, NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF,
};
use objc2_foundation::{NSArray, NSString};
const MAX: usize = 1024 * 1024;
pub enum Paste {
    Bytes(Vec<u8>),
    Notice(&'static str),
}
pub fn paste(board: &NSPasteboard, bracketed: bool) -> Paste {
    unsafe {
        if let Some(s) = board.stringForType(NSPasteboardTypeString) {
            payload(&s.to_string(), bracketed)
        } else if board
            .availableTypeFromArray(&NSArray::from_slice(&[
                NSPasteboardTypePNG,
                NSPasteboardTypeTIFF,
            ]))
            .is_some()
        {
            Paste::Notice("Image: use ⇧⌘V to send Ctrl-V to an image-aware tool")
        } else {
            Paste::Notice("No plain text on the clipboard")
        }
    }
}
fn payload(s: &str, bracketed: bool) -> Paste {
    if s.len() > MAX {
        return Paste::Notice("Clipboard text exceeds 1 MiB");
    }
    if s.chars()
        .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
    {
        return Paste::Notice("Clipboard text contains terminal controls");
    }
    if !bracketed && s.contains(['\n', '\r', '\t']) {
        return Paste::Notice("Multiline or tabbed paste requires bracketed paste mode");
    }
    let mut b = Vec::with_capacity(s.len() + 12);
    if bracketed {
        b.extend_from_slice(b"\x1b[200~");
    }
    b.extend_from_slice(s.as_bytes());
    if bracketed {
        b.extend_from_slice(b"\x1b[201~");
    }
    Paste::Bytes(b)
}
pub fn copy(board: &NSPasteboard, bytes: &[u8]) -> bool {
    if bytes.len() > MAX {
        return false;
    }
    let Ok(s) = std::str::from_utf8(bytes) else {
        return false;
    };
    let value = NSString::from_str(s);
    board.clearContents();
    unsafe { board.setString_forType(&value, NSPasteboardTypeString) }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_private_pasteboard_round_trip() {
        let b = NSPasteboard::pasteboardWithUniqueName();
        assert!(copy(&b, "你好\nworld".as_bytes()));
        assert!(
            matches!(paste(&b,true),Paste::Bytes(v) if v=="\x1b[200~你好\nworld\x1b[201~".as_bytes())
        );
        unsafe {
            let _: () = objc2::msg_send![&*b, releaseGlobally];
        }
    }
    #[test]
    fn paste_rejects_injected_delimiters_and_unsafe_raw_multiline() {
        assert!(matches!(payload("x\x1b[201~y", true), Paste::Notice(_)));
        assert!(matches!(payload("line\n", false), Paste::Notice(_)));
        assert!(matches!(payload("plain", false), Paste::Bytes(_)));
    }
}
