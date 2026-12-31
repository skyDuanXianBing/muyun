use regex::Regex;
use std::sync::LazyLock;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

static ESCAPES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)(?:\x1b\]|\x{009d}).*?(?:\x07|\x1b\\|\x{009c}|$)|(?:\x1b\[|\x{009b})[0-?]*[ -/]*[@-~]|\x1b.").expect("fixed terminal escape pattern")
});
fn clean(raw: &str) -> String {
    ESCAPES.replace_all(raw, "").chars().filter(|c| (!c.is_control() || c.is_whitespace()) && !matches!(c, '\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}')).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}
fn shorten(s: &str) -> String {
    let mut out = String::new();
    let mut width = 0;
    for g in s.graphemes(true) {
        let w = g.width();
        if width + w > 64 || out.len() + g.len() > 256 {
            break;
        }
        width += w;
        out.push_str(g);
    }
    out.trim().to_owned()
}
pub(super) fn name(raw: &str) -> Option<String> {
    let text = shorten(&clean(raw));
    (!text.is_empty()).then_some(text)
}
/// A generated list placeholder is not a name. Allow the OSC fallback
/// before choosing a placeholder on a live surface.
pub(super) fn live_fallback(text: String) -> String {
    if text == "未命名会话" {
        String::new()
    } else {
        text
    }
}

/// Both active surfaces consume the stripped OSC value. Pi's one-part
/// default is the directory, not a name; never promote a path to a title.
pub(super) fn window(source: &str, raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    let text = match source {
        "pi" => match raw.strip_prefix("π - ") {
            Some(s) => s.rsplit_once(" - ")?.0,
            None => raw,
        },
        "claude" | "cc101"
            if !raw.eq_ignore_ascii_case("claude code") && !raw.eq_ignore_ascii_case("claude") =>
        {
            raw
        }
        "codex" if !raw.eq_ignore_ascii_case("codex") => raw,
        _ => return None,
    };
    name(text).filter(|s| !s.starts_with(['/', '~', '\\']) && !s.contains(":\\"))
}

/// Child detection precedes any title normalization (including removal of commands).
pub(super) fn child(raw: &str) -> bool {
    raw.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .starts_with("【角色：")
}
// Pure projection of the desktop's generated names; never read a path
// supplied by a historical event. Do not treat arbitrary paths as images.
pub(super) fn staged_image(line: &str) -> bool {
    let Some((home, tail)) =
        line.split_once("/Library/Caches/local.muyun.desktop/attachments/draft-")
    else {
        return false;
    };
    let Some((dir, file)) = tail.split_once("/file-") else {
        return false;
    };
    let Some((file, ext)) = file.split_once('.') else {
        return false;
    };
    let generated = |s: &str| {
        (6..=96).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    home.starts_with('/')
        && !home.contains('\n')
        && generated(dir)
        && generated(file)
        && matches!(ext, "png" | "jpg" | "webp")
}
pub(super) fn photo_text(mut text: &str) -> (usize, &str) {
    let mut n = 0;
    while let Some((head, tail)) = text.split_once('\n') {
        if !staged_image(head) {
            break;
        }
        n += 1;
        text = tail;
    }
    if n > 0 && text == "请用 read 查看图片。" {
        text = ""
    }
    (n, text)
}
pub(super) fn first_sentence(raw: &str) -> String {
    let mut fenced = false;
    for line in raw.lines() {
        let line = clean(line);
        let line = line.trim_start_matches('>').trim();
        if line.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced
            || line.is_empty()
            || line.starts_with("$ ")
            || line.starts_with("[Pasted")
            || line.starts_with("[Image")
            || line.starts_with("[Attachment")
        {
            continue;
        }
        let first = line.split_whitespace().next().unwrap_or("");
        if matches!(
            first,
            "cd" | "ls"
                | "pwd"
                | "git"
                | "cargo"
                | "npm"
                | "python"
                | "python3"
                | "bash"
                | "sh"
                | "curl"
                | "cat"
                | "sudo"
                | "rg"
                | "docker"
        ) {
            continue;
        }
        let words = line
            .split_whitespace()
            .filter(|w| {
                !w.starts_with(['/', '~', '-'])
                    && !w.starts_with("./")
                    && !w.starts_with("../")
                    && !w.contains("://")
                    && !w.contains(":\\")
            })
            .collect::<Vec<_>>()
            .join(" ");
        let mut chars = words.char_indices().peekable();
        let mut end = words.len();
        while let Some((i, c)) = chars.next() {
            if "。！？!?".contains(c)
                || (c == '.' && chars.peek().is_none_or(|(_, n)| n.is_whitespace()))
            {
                end = i + c.len_utf8();
                break;
            }
        }
        let text = shorten(&words[..end]);
        if text.chars().any(char::is_alphanumeric) {
            return text;
        }
    }
    "未命名会话".into()
}
