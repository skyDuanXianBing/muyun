//! Bound screen evidence to the live editor, not to a preceding example.
//! No cursor/viewport queries: detection gets the same bottom snapshot as
//! agent.explain. Without a complete boundary keep all possible blockers.
use super::Agent;

fn border(line: &str) -> bool {
    line.starts_with("───") || line.starts_with("── ") && line.ends_with("──")
}

fn status(agent: Agent, line: &str) -> bool {
    match agent {
        Agent::Claude => {
            line.starts_with(['*', '·', '✢', '✳', '✶', '✻', '✽']) && line.contains('…')
        }
        Agent::Codex => line.starts_with(['•', '◦']) && line.contains(" to interrupt)"),
        Agent::Pi => {
            line.chars()
                .next()
                .is_some_and(|c| matches!(c, '\u{2800}'..='\u{28ff}'))
                && line.ends_with(" Working")
        }
        _ => false,
    }
}

pub(super) fn active(agent: Agent, screen: &str) -> &str {
    if !matches!(agent, Agent::Pi | Agent::Claude | Agent::Codex) {
        return screen;
    }
    let mut tail = screen
        .split_inclusive('\n')
        .rev()
        .map(|s| s.trim_end_matches(['\r', '\n']));
    let Some(bottom) = tail.by_ref().take(10).find(|s| border(s)) else {
        return screen;
    };
    let Some(top) = tail
        .by_ref()
        .find(|s| border(s) && s.len() >= bottom.len().saturating_sub(3))
    else {
        return screen;
    };
    let start = top.as_ptr() as usize - screen.as_ptr() as usize;
    let end = bottom.as_ptr() as usize - screen.as_ptr() as usize;
    let body = &screen[start + top.len()..end];
    let Some(first) = body.lines().nth(1) else {
        return screen;
    };
    let marker = match agent {
        Agent::Claude => '❯',
        Agent::Codex => '›',
        _ => '\0',
    };
    if agent != Agent::Pi
        && !first
            .strip_prefix(marker)
            .is_some_and(|v| v.is_empty() || v.starts_with([' ', '\u{a0}']))
    {
        return screen;
    }
    // The line above the box may be a real status row. Only an anchored
    // activity indicator may extend the live area into the transcript.
    let before = tail
        .find(|s| !s.trim().is_empty())
        .filter(|s| status(agent, s));
    let offset = before.map_or(start, |s| s.as_ptr() as usize - screen.as_ptr() as usize);
    if agent == Agent::Pi {
        // Pi's activity indicator is on/above its upper border. Its draft
        // and answer text are not activity signals.
        &screen[offset..start + top.len()]
    } else {
        &screen[offset..]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_last_complete_composer_owns_the_tail() {
        for (agent, marker) in [(Agent::Pi, ""), (Agent::Claude, "❯"), (Agent::Codex, "›")] {
            let quoted="esc to cancel\nesc to interrupt\nenter to confirm\nDo you want to proceed?\n❯ 1. Yes\nWorking (3s)\n──────\n❯\n──────\n› example\nWorking...";
            let input = format!("{quoted}\n\n──────\n{marker} \n──────\nfooter\n");
            assert!(!active(agent, &input).contains("cancel"));
            assert!(!active(agent, &input).contains("Working"));
            let modal =
                "──────\nConfirm action?\n❯ 1. Yes\n2. No\nEnter to confirm · Esc to cancel";
            assert_eq!(active(agent, modal), modal);
        }
    }
    #[test]
    fn adjacent_status_and_confirmation_footer_are_not_hidden() {
        let screen="old\n• Working (3s • esc to interrupt)\n\n──────\n› \n──────\nEnter to confirm · Esc to cancel";
        let live = active(Agent::Codex, screen);
        assert!(live.contains("esc to interrupt") && live.contains("Enter to confirm"));
        assert!(!live.contains("old"));
    }
}
