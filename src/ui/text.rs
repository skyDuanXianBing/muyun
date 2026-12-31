use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub(crate) fn display_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

pub(crate) fn truncate_end(text: &str, max_width: usize) -> String {
    if display_width(text) <= max_width {
        return text.to_string();
    }
    if max_width == 0 {
        return String::new();
    }
    if max_width == 1 {
        return "…".to_string();
    }

    let mut remaining = max_width - 1;
    let end = text
        .grapheme_indices(true)
        .find_map(|(offset, grapheme)| {
            let width = display_width(grapheme);
            if width > remaining {
                Some(offset)
            } else {
                remaining -= width;
                None
            }
        })
        .unwrap_or(text.len());
    format!("{}…", &text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_end_preserves_graphemes_at_the_cut() {
        assert_eq!(truncate_end("中文", 0), "");
        assert_eq!(truncate_end("中文", 1), "…");
        assert_eq!(truncate_end("👩‍💻中", 3), "👩‍💻…");
        assert_eq!(truncate_end("👩‍💻中", 2), "…");
        assert_eq!(truncate_end("e\u{301}中文", 2), "e\u{301}…");
    }

    #[test]
    fn truncate_end_uses_display_width() {
        let text = truncate_end("提交 herdr 的反馈", 16);

        assert_eq!(text, "提交 herdr 的反…");
        assert!(display_width(&text) <= 16);
    }
}
