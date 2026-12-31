#[cfg(test)]
#[path = "paste_tests.rs"]
mod tests;

// Only used after the empty-editor gate and the checked paste ACK.
// No fuzzy matching, line-count heuristics or suffixes on the initial draft.
use super::{rule, styled_line, ComposerFrame, Style};
use std::{
    ops::Range,
    time::{Duration, Instant},
};
use unicode_width::UnicodeWidthStr;

pub(in super::super) fn wait_for_paste(
    observe: impl Fn() -> Option<ComposerFrame>,
    source: &str,
    expected: &str,
    deadline: Instant,
    command: bool,
) -> bool {
    // Compare the editor, not the global revision: status animations outside
    // the editor can continue even when the pasted text is stationary.
    let mut prior = None;
    let mut since = Instant::now();
    let hold = Duration::from_millis(if expected.contains('@') { 500 } else { 160 });
    while Instant::now() < deadline {
        let sample = observe().and_then(|frame| {
            if source == "codex"
                && !command
                && super::recap_for(&frame, Some(expected)) == super::Recap::Dismissible
            {
                // A native chooser can hide the caret after an ACK. The
                // writer must see the same chooser again before issuing Esc.
                return Some(Sample {
                    text: expected.into(),
                    cursor: (u16::MAX, u16::MAX),
                });
            }
            rendered(&frame, source, expected, command)
        });
        if sample.is_none() || sample != prior {
            since = Instant::now();
            prior = sample;
        } else if since.elapsed() >= hold {
            return true;
        }
        std::thread::sleep(
            deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(60)),
        );
    }
    false
}

pub(super) fn has_menu(lines: &[&str], range: &Range<usize>) -> bool {
    // Only the selector directly attached to the composer is relevant.
    // Transcripts can quote a complete menu. Footer titles can quote a
    // shortcut too, so don't treat a substring in a title as a button.
    let selector = lines[..range.start]
        .iter()
        .rev()
        .find(|s| !rule(s) && !s.trim().is_empty())
        .is_some_and(|s| {
            let bar = s.trim().to_ascii_lowercase();
            bar.contains("enter/tab insert")
                && (bar.contains("esc close") || bar.contains("↑/↓ select"))
        });
    selector
        || lines[range.end..].iter().any(|s| {
            let s = s.trim().to_ascii_lowercase();
            s.starts_with(['›', '❯', '→', '>'])
                || s == "mentions"
                || s.split(['·', '•']).map(str::trim).any(|key| {
                    [
                        "enter/tab insert",
                        "esc close",
                        "esc to cancel",
                        "esc to dismiss",
                        "enter to select",
                        "enter to confirm",
                        "tab to complete",
                        "↑/↓ select",
                        "↑↓ to navigate",
                        "tab to accept",
                        "esc to exit",
                        "esc to close",
                    ]
                    .iter()
                    .any(|k| {
                        key.strip_prefix(k)
                            .is_some_and(|rest| rest.is_empty() || rest.starts_with("  "))
                    })
                })
        })
}

fn region(lines: &[&str], source: &str, y: usize) -> Option<Range<usize>> {
    if source == "codex" {
        let start = lines
            .get(..=y)?
            .iter()
            .rposition(|line| line.trim_start().starts_with('›'))?;
        // A native image chip reserves blank preview rows *inside* the
        // upper border. The first editable line is still the marker, and
        // only a matching checked paste can authorize a subsequent part.
        if lines[start].trim_start().starts_with("› [Image #") {
            // Codex 0.180 also uses a borderless composer on a light
            // background. Preview padding then has no enclosing rules.
            // Never search through transcript prose for a distant rule.
            let upper = lines[..start]
                .iter()
                .rev()
                .find(|s| !s.trim().is_empty())
                .is_some_and(|s| rule(s));
            if let Some(bottom) = lines[start + 1..]
                .iter()
                .position(|s| rule(s))
                .filter(|_| upper)
                .map(|i| start + 1 + i)
            {
                return (lines.len() <= bottom + 10).then_some(start..bottom);
            }
            // Fall through to the ordinary cursor-bounded, blank-footer
            // check. Menu and full paste matching still run afterwards.
        }
        if start == 0 || !rule(lines[start - 1]) {
            if lines.len() > y + 6 || lines.get(y + 1).is_some_and(|l| !l.trim().is_empty()) {
                return None;
            }
            return Some(start..y + 1);
        }
    }
    let mut borders = lines.iter().enumerate().rev().filter_map(|(i, line)| {
        (rule(line) || source == "pi" && super::pi_working(line)).then_some(i)
    });
    let (bottom, top) = (borders.next()?, borders.next()?);
    (bottom > top + 1 && lines.len() <= bottom + 10).then_some(top + 1..bottom)
}

fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn folded(source: &str, display: &str, expected: &str) -> bool {
    let breaks = expected.bytes().filter(|b| *b == b'\n').count();
    let (prefix, count) = match source {
        "pi" => ("[paste #", breaks + 1),
        "claude" | "cc101" => ("[Pasted text #", breaks),
        "codex" => {
            return display == format!("[Pasted Content {} chars]", expected.chars().count())
        }
        _ => return false,
    };
    let Some((serial, rest)) = display
        .strip_prefix(prefix)
        .and_then(|s| s.split_once(" +"))
    else {
        return false;
    };
    !serial.is_empty()
        && serial.bytes().all(|b| b.is_ascii_digit())
        && rest == format!("{count} lines]")
}

fn overflow(expected: &str, cols: usize, rows: usize) -> bool {
    // A suffix alone is not sufficient. Require the input to exceed the
    // available number of rows even before word wrapping.
    cols > 0
        && expected
            .split('\n')
            .map(|s| s.width().div_ceil(cols).max(1))
            .sum::<usize>()
            > rows
}

#[derive(PartialEq)]
pub(super) struct Sample {
    text: String,
    cursor: (u16, u16),
}

pub(super) fn rendered(
    frame: &ComposerFrame,
    source: &str,
    expected: &str,
    command: bool,
) -> Option<Sample> {
    let lines = frame.plain.lines().collect::<Vec<_>>();
    let cursor = frame.cursor;
    let pi = source == "pi";
    let region = region(&lines, source, cursor.y.into())?;
    if has_menu(&lines, &region) || (!pi && !region.contains(&usize::from(cursor.y))) {
        return None;
    }
    let first = lines[region.start];
    let prefix = if pi {
        0
    } else {
        let marker = if source == "codex" { '›' } else { '❯' };
        let rest = first.trim_start().strip_prefix(marker)?;
        if !rest.is_empty() && !rest.starts_with([' ', '\u{a0}']) {
            return None;
        }
        first.chars().take_while(|c| c.is_whitespace()).count() + 2
    };
    let mut formatted = frame.ansi.lines().skip(region.start);
    let mut style = Style::default();
    let mut text = String::new();
    let mut end_caret = false;
    let mut up = false;
    for i in region.clone() {
        let glyphs = styled_line(formatted.next()?, &mut style)?;
        let row = glyphs.iter().map(|g| g.0).collect::<String>();
        if row.trim_end() != lines[i].trim_end() {
            return None;
        }
        let start = if i == region.start { prefix } else { 0 };
        if i != region.start {
            text.push('\n')
        }
        if command {
            // Do not apply the normal message folding/whitespace heuristics to
            // commands. A hidden suffix, wrapped input or menu cannot authorize Enter.
            if region.len() != 1 || !expected.starts_with(['/', '$']) {
                return None;
            }
            let input = glyphs.get(start..)?;
            let body = input.iter().map(|(c, _)| *c).collect::<String>();
            let key = expected.trim_end_matches(' ');
            let tail = body.strip_prefix(key)?;
            let n = key.chars().count();
            if input[..n].iter().any(|(_, s)| s.faint) {
                return None;
            }
            if !tail.trim_end_matches(' ').is_empty() {
                // cc101 2.1.358 shows this specific grey argument placeholder
                // after /compact. Neither plain text nor a different hint qualifies.
                if !matches!(source, "cc101" | "claude")
                    || key != "/compact"
                    || tail.trim_end_matches(' ')
                        != "  <optional custom summarization instructions>"
                    || !input[n + 2..]
                        .iter()
                        .filter(|(c, _)| !c.is_whitespace())
                        .all(|(_, s)| {
                            s.fg == Some(u32::from_be_bytes([1, 168, 168, 168])) && !s.inverse
                        })
                    || input[..n]
                        .iter()
                        .any(|(_, s)| s.fg == Some(u32::from_be_bytes([1, 168, 168, 168])))
                {
                    return None;
                }
            }
            return Some(Sample {
                text: body,
                cursor: (cursor.x, cursor.y),
            });
        }
        let count = glyphs.len();
        for (n, (ch, style)) in glyphs.into_iter().enumerate().skip(start) {
            if ch == '↑'
                && style.faint
                && source == "codex"
                && i == region.start
                && n + 1 == count
                && row.width() == usize::from(frame.cols)
            {
                up = true;
                continue;
            }
            if style.faint && !ch.is_whitespace() {
                return None;
            }
            if style.inverse && ch == ' ' {
                // A reverse blank before the text belongs to the Pi hint,
                // not to an accepted paste with the same wording.
                if i == region.start && n == start {
                    return None;
                }
                end_caret = i + 1 == region.end && n + 1 == count;
            }
            text.push(ch);
        }
    }
    let visible = compact(&text);
    if visible.is_empty() {
        return None;
    }
    let original = compact(expected);
    if visible != original && !folded(source, text.trim(), expected) {
        let bottom = region.end - 1;
        let cursor_at_end = (pi && !cursor.visible && end_caret)
            || (usize::from(cursor.y) == bottom && usize::from(cursor.x) == lines[bottom].width());
        let cols = usize::from(frame.cols).saturating_sub(prefix);
        if !cursor_at_end
            || !(up || overflow(expected, cols, region.len()))
            || (region.len() < 2 && !up)
            || !original.ends_with(&visible)
        {
            return None;
        }
    }
    Some(Sample {
        text,
        cursor: (cursor.x, cursor.y),
    })
}
