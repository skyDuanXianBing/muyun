use super::*;
#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn muyun_original_image(bytes: *const u8, len: usize) -> i32;
}
// A valid PNG can have a one-frame APNG control chunk. Reject animation
// explicitly even when the system decoder reports only a single frame.
fn animated(data: &[u8], png: bool) -> bool {
    let mut chunks = &data[if png { 8 } else { 12 }..];
    while let Some(header) = chunks.get(..8) {
        let (kind, len) = if png {
            (
                &header[4..],
                u32::from_be_bytes(header[..4].try_into().expect("length")) as usize,
            )
        } else {
            (
                &header[..4],
                u32::from_le_bytes(header[4..].try_into().expect("length")) as usize,
            )
        };
        if matches!(kind, b"acTL" | b"fcTL" | b"ANIM" | b"ANMF")
            || kind == b"VP8X" && chunks.get(8).is_some_and(|v| v & 2 != 0)
        {
            return true;
        }
        let step = if png { 12 + len } else { 8 + len + (len & 1) };
        let Some(rest) = chunks.get(step..) else {
            return true;
        };
        chunks = rest;
    }
    false
}
pub(super) fn checked(data: Vec<u8>) -> Result<Asset, Value> {
    if data.len() > MAX {
        return Err(json!({"code":"too_large","size":data.len()}));
    }
    let mime = match super::super::super::files::sniff(&data) {
        Some("image/png") if !animated(&data, true) => "image/png",
        Some("image/jpeg") => "image/jpeg",
        Some("image/webp") if !animated(&data, false) => "image/webp",
        _ => return Err(error("unsupported")),
    };
    // SAFETY: ImageIO inspects a borrowed immutable buffer synchronously.
    match unsafe { muyun_original_image(data.as_ptr(), data.len()) } {
        1 => Ok(Asset { mime, data }),
        2 => Err(json!({"code":"too_large","size":data.len()})),
        _ => Err(error("unsupported")),
    }
}
