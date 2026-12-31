//! A shell left in the background is not an active foreground response.
//! This is a send-only exception; it never changes the session or stop state.
use super::{editor_rows, paste, ComposerFrame};
use crate::detect::{AgentDetection, AgentState};
use std::sync::LazyLock;

pub(in super::super) fn background_only(
    frame: &ComposerFrame,
    live: &AgentDetection,
    enter: bool,
) -> bool {
    if !live.visible_idle
        || live.state != AgentState::Idle
        || live.visible_working
        || live.visible_blocker
        || live.skip_state_update
    {
        return false;
    }
    let lines: Vec<_> = frame.plain.lines().collect();
    let Some(range) = editor_rows(&lines, "cc101", frame.cursor.y.into()) else {
        return false;
    };
    if !range.contains(&usize::from(frame.cursor.y))
        || !lines[range.start].trim_start().starts_with('❯')
        || paste::has_menu(&lines, &range)
    {
        return false;
    }
    let Some(summary) = lines[..range.start - 1]
        .iter()
        .rev()
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
    else {
        return false;
    };
    // The two counters must agree and the foreground completion must be
    // immediately above this editor, not an older answer in scrollback.
    static DONE: LazyLock<Option<regex::Regex>> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"^[✻✢✳✶✽·*] [A-Za-z]+ for (?:[0-9]+[hms] ){1,3}· done ",
            r"(?:[01]?[0-9]|2[0-3]):[0-5][0-9] · ([1-9][0-9]* shells?) still running$"
        ))
        .ok()
    });
    let Some(done) = DONE.as_ref().and_then(|re| re.captures(summary)) else {
        return false;
    };
    let footer = &lines[range.end + 1..];
    !footer
        .iter()
        .any(|line| line.to_ascii_lowercase().contains("esc to interrupt"))
        && footer.iter().any(|line| {
            let mut items = line.split('·').map(str::trim);
            if !items.any(|s| s == &done[1]) {
                return false;
            }
            match items.next() {
                // A nonempty paste hides both shortcuts. Only the Enter
                // stage may use the abbreviated footer, and the caller
                // must still match every pasted character and its cursor.
                None => enter,
                Some("↓ to manage") => true,
                Some("← for agents") => items.next() == Some("↓ to manage"),
                _ => false,
            }
        })
}
