use super::*;
use std::collections::VecDeque;
pub const MAX: u64 = 64 * 1024 * 1024;
struct Ticket {
    key: String,
    page: u64,
    path: PathBuf,
    rev: String,
    inline: bool,
}
#[derive(Default, Clone)]
pub struct Tickets(Arc<Mutex<VecDeque<Ticket>>>);
pub fn key() -> String {
    let mut nonce = [0u8; 16];
    // SAFETY: macOS arc4random_buf fills exactly the specified buffer.
    unsafe { libc::arc4random_buf(nonce.as_mut_ptr().cast(), nonce.len()) }
    format!("{:032x}", u128::from_le_bytes(nonce))
}
impl Tickets {
    pub fn issue(&self, page: u64, path: &Path, meta: &Metadata, inline: bool) -> String {
        let key = key();
        let url = format!("app-file://preview/{key}");
        let mut tickets = self.0.lock().expect("tickets");
        if tickets.len() >= 2048 {
            tickets.pop_front();
        }
        tickets.push_back(Ticket {
            key,
            page,
            path: path.to_owned(),
            rev: revision(meta),
            inline,
        });
        url
    }
    pub fn take(&self, page: u64, key: &str) -> Option<Asset> {
        let ticket = {
            let mut q = self.0.lock().ok()?;
            let index = q.iter().position(|t| t.key == key && t.page == page)?;
            q.remove(index)?
        };
        if ticket.path.canonicalize().ok()? != ticket.path {
            return None;
        }
        let (file, meta) = regular(&ticket.path).ok()?;
        if meta.len() > MAX || ticket.rev != revision(&meta) {
            return None;
        }
        let mut data = Vec::new();
        file.take(MAX + 1).read_to_end(&mut data).ok()?;
        let mime = sniff(&data)?;
        if data.len() as u64 != meta.len() || ticket.inline && !mime.starts_with("image/") {
            return None;
        }
        Some(Asset { mime, data })
    }
}
pub fn candidate(p: &Path) -> bool {
    matches!(
        p.extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tiff" | "tif" | "avif" | "heic"
    )
}
pub fn sniff(b: &[u8]) -> Option<&'static str> {
    Some(match b {
        [137, 80, 78, 71, 13, 10, 26, 10, ..] => "image/png",
        [255, 216, 255, ..] => "image/jpeg",
        _ if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") => "image/gif",
        _ if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") => "image/webp",
        _ if b.starts_with(b"BM") && b.get(6..10) == Some(&[0; 4]) => "image/bmp",
        _ if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") => "image/tiff",
        _ if b.get(4..12) == Some(b"ftypavif") => "image/avif",
        _ if b.get(4..12) == Some(b"ftypheic") => "image/heic",
        _ if b.starts_with(b"%PDF-") => "application/pdf",
        _ => return None,
    })
}
