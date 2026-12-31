//! Only bundled resources and opaque, single-use capabilities. Never translate a
//! web-supplied path into a filesystem path outside the signed UI directory.
use std::{fs, path::Path};
pub const INDEX: &str = "app-ui://ui/index.html";
pub struct Asset {
    pub mime: &'static str,
    pub data: Vec<u8>,
}
pub fn allowed(url: &str, main: bool) -> bool {
    if main {
        url == INDEX
    } else {
        url == "about:srcdoc" || token(url).is_some()
    }
}
pub fn token(url: &str) -> Option<&str> {
    url.strip_prefix("app-file://preview/")
        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
pub fn bundled(root: &Path, url: &str) -> Option<Asset> {
    let relative = url.strip_prefix("app-ui://ui/")?;
    if relative.len() > 1024
        || relative.split('/').any(|s| {
            s.is_empty()
                || s.starts_with('.')
                || matches!(s, "mock" | "tests" | "tools" | "demo.html")
                || !s
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-@".contains(&c))
        })
    {
        return None;
    }
    let mime = match relative.rsplit_once('.')?.1 {
        "html" if url == INDEX => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "json" => "application/json",
        _ => return None,
    };
    let file = root.join(relative).canonicalize().ok()?;
    if !file.starts_with(root) || !file.is_file() {
        return None;
    }
    Some(Asset {
        mime,
        data: fs::read(file).ok()?,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_entry_point_can_be_the_top_level_document() {
        for url in [
            "https://example.org",
            "file:///tmp/index.html",
            "about:srcdoc",
            "app-ui://ui/index.html?x",
            "app-ui://ui@evil/index.html",
            "app-file://preview/0123456789abcdef0123456789abcdef",
        ] {
            assert!(!allowed(url, true))
        }
        assert!(allowed(INDEX, true));
        assert!(!allowed(INDEX, false));
        assert!(allowed("about:srcdoc", false));
        assert!(!allowed("app-file://preview/../etc/passwd", false));
    }
    #[test]
    fn static_root_is_closed() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging/probe");
        assert!(bundled(&root, INDEX).is_some());
        assert!(bundled(&root, "app-ui://ui/probe.js")
            .unwrap()
            .mime
            .starts_with("text/javascript"));
        for path in [
            "../Info.plist",
            "mock/index.html",
            "../probe/index.html",
            "%2e%2e/probe/probe.js",
            "probe.js?x",
            "/index.html",
        ] {
            assert!(bundled(&root, &format!("app-ui://ui/{path}")).is_none())
        }
    }
}
