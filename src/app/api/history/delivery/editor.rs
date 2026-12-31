//! Inspect only a stationary, bottom-of-buffer composer. Ghostty has already
//! interpreted the PTY stream; its formatted viewport preserves per-cell SGR
//! (in particular, faint is not the same thing as a grey foreground).
mod background;
mod paste;
pub(super) use background::background_only;
mod recap;
use crate::pane::ComposerFrame;
#[cfg(test)]
use crate::terminal::TerminalRuntime;
pub(super) use paste::wait_for_paste;
pub(super) use recap::{focused_paste, recap, recap_for, wait_dismissed, wait_retracted, Recap};
pub(super) fn matches_paste(
    frame: &ComposerFrame,
    source: &str,
    text: &str,
    command: bool,
) -> bool {
    paste::rendered(frame, source, text, command).is_some()
}

#[derive(Clone, Copy, Default)]
struct Style {
    faint: bool,
    inverse: bool,
    fg: Option<u32>,
}
impl Style {
    fn sgr(&mut self, params: &str) -> Option<()> {
        let mut parts = params.split(';').map(|n| {
            if n.is_empty() {
                Some(0)
            } else {
                n.parse::<u8>().ok()
            }
        });
        while let Some(code) = parts.next() {
            let code = code?;
            match code {
                0 => *self = Self::default(),
                2 => self.faint = true,
                22 => self.faint = false,
                7 => self.inverse = true,
                27 => self.inverse = false,
                39 => self.fg = None,
                38 | 48 | 58 => {
                    let color = match parts.next()?? {
                        5 => u32::from(parts.next()??),
                        2 => {
                            u32::from_be_bytes([1, parts.next()??, parts.next()??, parts.next()??])
                        }
                        _ => return None,
                    };
                    if code == 38 {
                        self.fg = Some(color)
                    }
                }
                30..=37 | 90..=97 => self.fg = Some(256 + u32::from(code)),
                1 | 3..=5 | 9 | 21 | 23..=25 | 29 | 40..=47 | 49 | 59 | 100..=107 => (),
                _ => return None,
            }
        }
        Some(())
    }
}

fn styled_line(mut line: &str, style: &mut Style) -> Option<Vec<(char, Style)>> {
    let mut chars = Vec::new();
    while !line.is_empty() {
        if let Some(escape) = line.strip_prefix("\x1b[") {
            let (params, rest) = escape.split_once('m')?;
            style.sgr(params)?;
            line = rest;
        } else {
            let c = line.chars().next()?;
            if c.is_control() {
                return None;
            }
            chars.push((c, *style));
            line = &line[c.len_utf8()..];
        }
    }
    Some(chars)
}

fn rule(s: &str) -> bool {
    s.trim().starts_with("───")
}

pub(super) fn pi_working(s: &str) -> bool {
    let Some((spinner, line)) = s
        .trim()
        .strip_prefix("── ")
        .and_then(|s| s.split_once(" Working "))
    else {
        return false;
    };
    spinner.chars().count() == 1
        && "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏".contains(spinner)
        && line.starts_with("───")
        && line.chars().all(|c| c == '─')
}
fn editor_rows(lines: &[&str], source: &str, cursor: usize) -> Option<std::ops::Range<usize>> {
    // Classic Codex has no lines. A nonempty continuation is not a footer.
    if source == "codex"
        && lines.get(cursor)?.trim_start().starts_with('›')
        && (cursor == 0 || !rule(lines[cursor - 1]))
    {
        if lines.len() > cursor + 6 || lines.get(cursor + 1).is_some_and(|s| !s.trim().is_empty()) {
            return None;
        }
        return Some(cursor..cursor + 1);
    }
    let mut rules = lines
        .iter()
        .enumerate()
        .rev()
        .take(18)
        .filter_map(|(i, s)| (rule(s) || source == "pi" && pi_working(s)).then_some(i));
    let (bottom, top) = (rules.next()?, rules.next()?);
    (bottom > top + 1 && lines.len() <= bottom + 10).then_some(top + 1..bottom)
}

// Ctrl-U is only lossless for a plain, fully visible line with the cursor
// at its end. Never clear an attachment, folded paste, selector or command.
pub(super) fn erasable<'a>(f: &'a ComposerFrame, source: &str) -> Option<&'a str> {
    exact_line(f, source, None)
}

// Private undo of a checked setting command only. The caller also holds
// the original foreground and input revision, and the current frame's seq.
pub(super) fn own_command(f: &ComposerFrame, source: &str, command: &str) -> bool {
    command.starts_with('/') && exact_line(f, source, Some(command)) == Some(command)
}

fn exact_line<'a>(f: &'a ComposerFrame, source: &str, command: Option<&str>) -> Option<&'a str> {
    use unicode_width::UnicodeWidthStr;
    let lines = f.plain.lines().collect::<Vec<_>>();
    // Completion suggestions may take ten or more rows on a narrow
    // Claude terminal. Pin this exception to the checked command only.
    let range = if command.is_some() && source == "cc101" {
        let y = usize::from(f.cursor.y);
        if lines.len() > y + 18 || lines.get(y + 2..)?.iter().any(|line| rule(line)) {
            return None;
        }
        y..y + 1
    } else {
        editor_rows(&lines, source, f.cursor.y.into())?
    };
    if range.len() != 1
        || range.start == 0
        || !rule(lines[range.start - 1])
        || !lines.get(range.end).is_some_and(|s| rule(s))
        || command.is_none() && paste::has_menu(&lines, &range)
    {
        return None;
    }
    let row = lines[range.start].trim_end();
    let text = if source == "pi" {
        row
    } else {
        if usize::from(f.cursor.y) != range.start || usize::from(f.cursor.x) != row.width() {
            return None;
        }
        let marker = if source == "codex" { '›' } else { '❯' };
        row.strip_prefix(marker)?.strip_prefix([' ', '\u{a0}'])?
    };
    if text.trim().is_empty()
        || command.is_none() && text.trim_start().starts_with(['!', '/', '>', '$'])
        || command.is_some_and(|cmd| text != cmd)
        || text.contains(['[', ']', '@', '↑', '↓', '…'])
        || row.width() + 2 >= usize::from(f.cols)
    {
        return None;
    }
    let glyphs = styled_line(f.ansi.lines().nth(range.start)?, &mut Style::default())?;
    if glyphs.iter().any(|(ch, s)| s.faint && !ch.is_whitespace()) {
        return None;
    }
    if source == "pi" {
        let mut caret = glyphs.iter().enumerate().filter(|(_, (_, s))| s.inverse);
        let (pos, (ch, _)) = caret.next()?;
        if *ch != ' ' || pos != row.chars().count() || caret.next().is_some() {
            return None;
        }
    }
    Some(text)
}

fn same_hint(text: &str, mut hint: &str) -> bool {
    // Line wrapping may consume a separating space, but never drop a word.
    for row in text.lines() {
        let Some(rest) = hint.trim_start().strip_prefix(row.trim()) else {
            return false;
        };
        hint = rest;
    }
    hint.trim().is_empty()
}

#[cfg(test)]
pub(super) fn accepts(
    runtime: &TerminalRuntime,
    source: &str,
    expected: &str,
    hint: Option<&str>,
) -> bool {
    let Some(frame) = runtime.composer_observer()() else {
        return false;
    };
    if !expected.is_empty() {
        return paste::rendered(&frame, source, expected, false).is_some();
    }
    inspect(&frame, source, hint) == Composer::Empty
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum Composer {
    Empty,
    Draft,
    Unrecognized,
}
pub(super) fn inspect(frame: &ComposerFrame, source: &str, hint: Option<&str>) -> Composer {
    classify(frame, source, hint, &mut None)
}

pub(super) fn suggestion(frame: &ComposerFrame) -> Option<String> {
    let mut text = None;
    if classify(frame, "cc101", None, &mut text) != Composer::Empty {
        return None;
    }
    let text = text?;
    let text = text.trim();
    if text.is_empty()
        || text.len() > 2048
        || text.starts_with(['!', '/', '>', '@', '#', '?', '\\'])
        || ["Try \"", "Try “", "Try '"]
            .iter()
            .any(|prefix| text.starts_with(prefix))
        || text.chars().any(char::is_control)
    {
        return None;
    }
    Some(text.into())
}

fn classify(
    frame: &ComposerFrame,
    source: &str,
    hint: Option<&str>,
    suggestion: &mut Option<String>,
) -> Composer {
    let ComposerFrame {
        cursor,
        plain,
        ansi,
        ..
    } = frame;
    let lines = plain.lines().collect::<Vec<_>>();
    let Some(range) = editor_rows(&lines, source, cursor.y.into()) else {
        return Composer::Unrecognized;
    };
    if paste::has_menu(&lines, &range)
        || source != "pi"
            && lines[range.end..]
                .iter()
                .any(|s| s.trim_start().starts_with(['↑', '↓']))
    {
        return Composer::Unrecognized;
    }
    let pi = source == "pi";
    let first = lines[range.start];
    let prefix = if pi {
        0
    } else {
        let marker = if source == "codex" { '›' } else { '❯' };
        let Some(rest) = first.trim_start().strip_prefix(marker) else {
            return Composer::Unrecognized;
        };
        if !rest.is_empty() && !rest.starts_with([' ', '\u{a0}']) {
            return Composer::Unrecognized;
        }
        first.chars().take_while(|c| c.is_whitespace()).count() + 2
    };
    if !pi && !range.contains(&usize::from(cursor.y)) {
        return Composer::Unrecognized;
    }
    let at_start = usize::from(cursor.y) == range.start && usize::from(cursor.x) == prefix;
    let mut formatted = ansi.lines().skip(range.start);
    let mut style = Style::default();
    let mut text = String::new();
    let mut caret = false;
    let mut end_caret = false;
    let mut all_faint = true;
    let mut inverse_initial = false;
    let mut any_faint = false;
    let mut uniform_color = true;
    let mut color = None;
    for i in range.clone() {
        let Some(glyphs) = formatted.next().and_then(|s| styled_line(s, &mut style)) else {
            return Composer::Unrecognized;
        };
        let row = glyphs.iter().map(|g| g.0).collect::<String>();
        if row.trim_end() != lines[i].trim_end() {
            return Composer::Unrecognized;
        }
        let start = if i == range.start { prefix } else { 0 };
        if i != range.start {
            text.push('\n')
        }
        for (n, (ch, style)) in glyphs.into_iter().enumerate().skip(start) {
            if style.inverse {
                if i == range.start && n == start && ch == ' ' {
                    caret = true
                } else if source == "cc101" && at_start && i == range.start && n == start {
                    // Claude can paint the caret over the first suggested glyph.
                    // Never discard that glyph or accept a one-cell real draft.
                    inverse_initial = true;
                    text.push(ch);
                    continue;
                } else if pi && ch == ' ' && i + 1 == range.end {
                    end_caret = true;
                } else {
                    return Composer::Draft;
                }
            }
            text.push(ch);
            if ch.is_whitespace() {
                continue;
            }
            all_faint &= style.faint;
            any_faint |= style.faint;
            if color.is_none() {
                color = style.fg
            }
            uniform_color &= style.fg.is_some() && style.fg == color;
        }
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return if (pi && !end_caret) || at_start {
            Composer::Empty
        } else {
            Composer::Draft
        };
    }
    if pi
        && caret
        && (!cursor.visible || at_start)
        && (all_faint
            || (!any_faint && uniform_color && hint.is_some_and(|s| same_hint(trimmed, s))))
    {
        return Composer::Empty;
    }
    if !pi && at_start && all_faint && (!inverse_initial || any_faint) {
        if source == "cc101" && any_faint {
            *suggestion = Some(join_rows(
                &text,
                usize::from(frame.cols).saturating_sub(prefix),
            ));
        }
        return Composer::Empty;
    }
    Composer::Draft
}

// Hard wraps split words exactly at the edge; word wraps can consume
// the inter-word blank. Claude indents continuation rows by two cells.
fn join_rows(text: &str, width: usize) -> String {
    use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
    let mut joined = String::new();
    let mut previous = 0;
    for line in text.lines() {
        let row = line.trim();
        if row.is_empty() {
            continue;
        }
        if !joined.is_empty()
            && row.chars().next().is_some_and(|ch| {
                previous + ch.width().unwrap_or(1) <= width && ch.is_ascii_alphanumeric()
            })
            && joined.ends_with(|c: char| c.is_ascii_alphanumeric())
        {
            joined.push(' ');
        }
        joined.push_str(row);
        previous = row.width();
    }
    joined
}

#[cfg(test)]
mod tests;
