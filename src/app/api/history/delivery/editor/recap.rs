//! Codex can show a Recap chooser above a seemingly empty composer.
//! A shortcut substring, inactive transcript or ordinary menu is not enough.
#[cfg(test)]
mod tests;
use super::{styled_line, Composer, ComposerFrame, Style};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Recap {
    Absent,
    Blocked,
    Dismissible,
}

fn bar(s: &str) -> bool {
    s.len() >= 30 && s.chars().all(|c| c == '─')
}
fn dismissible(
    frame: &ComposerFrame,
    lines: &[&str],
    top: usize,
    expected: Option<&str>,
) -> Option<()> {
    let menu = lines.get(top.checked_sub(7)?..top)?;
    let year = menu[0]
        .trim()
        .strip_prefix("Your ")?
        .strip_suffix(" Codex Recap")?;
    if year.len() != 4
        || !year.bytes().all(|b| b.is_ascii_digit())
        || !menu[1].trim().is_empty()
        || menu[2].trim() != "› Watch now"
        || !matches!(menu[3].trim().strip_prefix("Don’t ask again for ").or_else(||menu[3].trim().strip_prefix("Don't ask again for ")),Some(y) if y==year)
        || !menu[4].trim().is_empty()
        || menu[5].trim() != "↑↓ choose · enter select · esc dismiss · type to continue"
        || !menu[6].trim().is_empty()
        || lines.len() > top + 17
    {
        return None;
    }
    // Require the native reverse-video selection and faint shortcut strip.
    for (i, selected) in [(top - 5, true), (top - 2, false)] {
        let glyphs = styled_line(frame.ansi.lines().nth(i)?, &mut Style::default())?;
        if glyphs.iter().map(|g| g.0).collect::<String>().trim() != lines[i].trim()
            || glyphs
                .iter()
                .any(|(c, s)| !c.is_whitespace() && !(if selected { s.inverse } else { s.faint }))
        {
            return None;
        }
    }
    if super::super::first_prompt_blocker(&frame.plain)
        || lines.iter().rev().take(20).any(|s| {
            let s = s.trim().to_ascii_lowercase();
            [
                "update available",
                "update now",
                "upgrade codex",
                "usage limit",
                "buy credits",
                "purchase credits",
                "press enter to confirm",
                "esc to interrupt",
                "do you want to proceed",
                "sign in",
                "log in",
            ]
            .iter()
            .any(|v| s.contains(v))
        })
    {
        return None;
    }
    if let Some(expected) = expected {
        // A late chooser can hide the caret. This evidence permits Esc
        // only; continuation requires a new, focused paste observation.
        return staged_row(frame, lines, top, expected).then_some(());
    }
    if !bar(lines.get(top + 2)?.trim()) || lines.len() > top + 9 {
        return None;
    }
    if super::inspect(frame, "codex", None) == Composer::Empty {
        return Some(());
    }
    // The chooser may own the (hidden) cursor. In that case accept only the
    // exact empty-state placeholder, not an arbitrary string in a dim style.
    if frame.cursor.visible || lines[top + 1].trim() != "› Ask Codex to do anything" {
        return None;
    }
    let row = styled_line(frame.ansi.lines().nth(top + 1)?, &mut Style::default())?;
    (row.iter().map(|g| g.0).collect::<String>().trim() == lines[top + 1].trim()
        && row
            .iter()
            .skip(2)
            .all(|(c, s)| c.is_whitespace() || s.faint))
    .then_some(())
}
// No whitespace folding, partial suffix, multi-line text or preview prose.
fn staged_row(frame: &ComposerFrame, lines: &[&str], top: usize, expected: &str) -> bool {
    if expected.is_empty() || expected.contains(['\n', '\r']) {
        return false;
    }
    let Some(row) = (top + 1..lines.len()).find(|&i| !lines[i].trim().is_empty()) else {
        return false;
    };
    if row > top + 1 && !expected.starts_with("[Image #1] ") {
        return false;
    }
    let Some(input) = lines[row].strip_prefix("› ") else {
        return false;
    };
    if !(input == expected
        || (expected.starts_with("[Image #1] ")
            && expected.strip_suffix("] ").is_some()
            && input == expected.trim_end()))
        || !lines.get(row + 1).is_some_and(|s| bar(s.trim()))
        || lines.len() > row + 8
        || super::paste::has_menu(lines, &(row..row + 1))
    {
        return false;
    }
    frame
        .ansi
        .lines()
        .nth(row)
        .and_then(|s| styled_line(s, &mut Style::default()))
        .is_some_and(|glyphs| {
            glyphs.iter().map(|g| g.0).collect::<String>().trim_end() == lines[row].trim_end()
                && glyphs
                    .iter()
                    .skip(2)
                    .all(|(ch, style)| ch.is_whitespace() || !style.faint)
        })
}

pub(in super::super) fn recap(frame: &ComposerFrame) -> Recap {
    recap_for(frame, None)
}
pub(in super::super) fn recap_for(frame: &ComposerFrame, expected: Option<&str>) -> Recap {
    if !frame.plain.contains("Codex Recap")
        && !frame.plain.contains("type to continue")
        && !frame.plain.contains("esc dismiss")
    {
        return Recap::Absent;
    }
    let lines = frame.plain.lines().collect::<Vec<_>>();
    let mut borders = lines
        .iter()
        .enumerate()
        .rev()
        .take(18)
        .filter_map(|(i, s)| bar(s.trim()).then_some(i));
    let Some(top) = borders.nth(1) else {
        return Recap::Blocked;
    };
    if !lines[..top].iter().rev().take(7).any(|s| {
        s.trim().ends_with(" Codex Recap")
            || s.trim() == "› Watch now"
            || s.trim()
                .starts_with("↑↓ choose · enter select · esc dismiss")
    }) {
        return Recap::Absent;
    }
    if dismissible(frame, &lines, top, expected).is_some() {
        Recap::Dismissible
    } else {
        Recap::Blocked
    }
}

pub(in super::super) fn focused_paste(frame: &ComposerFrame, text: &str) -> bool {
    use unicode_width::UnicodeWidthStr;
    frame.cursor.visible
        && !text.contains(['\n', '\r'])
        && frame
            .plain
            .lines()
            .nth(frame.cursor.y.into())
            .and_then(|s| s.strip_prefix("› "))
            .is_some_and(|v| {
                v == text
                    || (text.starts_with("[Image #1] ")
                        && text.ends_with("] ")
                        && v == text.trim_end())
            })
        && usize::from(frame.cursor.x) == 2 + text.width()
        && super::matches_paste(frame, "codex", text, false)
}
pub(in super::super) fn wait_dismissed(
    observe: impl Fn() -> Option<ComposerFrame>,
    deadline: Instant,
    expected: Option<&str>,
) -> bool {
    let end = deadline.min(Instant::now() + Duration::from_millis(1500));
    let mut clean = false;
    while Instant::now() < end {
        let empty = observe().is_some_and(|f| {
            recap(&f) == Recap::Absent
                && !super::super::first_prompt_blocker(&f.plain)
                && match expected {
                    Some(text) => focused_paste(&f, text),
                    None => super::inspect(&f, "codex", None) == Composer::Empty,
                }
        });
        if clean && empty {
            return true;
        }
        clean = empty;
        std::thread::sleep(
            Duration::from_millis(65).min(end.saturating_duration_since(Instant::now())),
        );
    }
    false
}

pub(in super::super) fn wait_retracted(
    observe: impl Fn() -> Option<ComposerFrame>,
    deadline: Instant,
) -> bool {
    let end = deadline.min(Instant::now() + Duration::from_millis(850));
    let mut prior = false;
    while Instant::now() < end {
        // Dismissible requires the adjacent two borders, exactly one
        // empty input row and the same styled chooser. A leftover image
        // preview, hidden draft or a vanished menu stops the sequence.
        let empty = observe().is_some_and(|f| recap(&f) == Recap::Dismissible);
        if empty && prior {
            return true;
        }
        prior = empty;
        std::thread::sleep(
            Duration::from_millis(65).min(end.saturating_duration_since(Instant::now())),
        );
    }
    false
}
