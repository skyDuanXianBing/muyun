use super::{json, Card};
use unicode_width::UnicodeWidthStr;

fn bar(line: &str, c: char) -> bool {
    line.len() >= 30 && line.chars().all(|v| v == c)
}
fn safe(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 65536
        && !s.chars().any(|c| {
            matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200b}'..='\u{200f}')
                || c.is_control() && c != '\n'
        })
}
fn body(rendered: &str, native: Option<&str>, width: usize) -> Option<(String, bool)> {
    if !safe(rendered) {
        return None;
    }
    let clipped = rendered.contains(['…', '\n'])
        || rendered.contains("...")
        || rendered.contains("ctrl+o")
        || rendered.contains("more lines")
        || rendered.width() + 5 >= width;
    if let Some(full) = native {
        if !safe(full) {
            return Some((rendered.into(), true));
        }
        if full == rendered {
            return Some((full.into(), false));
        }
        // Never substitute a merely similar earlier call for clipped text.
        if let Some(prefix) = rendered
            .strip_suffix('…')
            .or_else(|| rendered.strip_suffix("..."))
        {
            let prefix = prefix.trim_end();
            if prefix.chars().count() >= 24
                && !prefix.contains('\n')
                && full.starts_with(prefix)
                && full.len() > prefix.len()
            {
                return Some((full.into(), false));
            }
        }
        return Some((rendered.into(), true));
    }
    Some((rendered.into(), clipped))
}

pub(super) fn parse(source: &str, screen: &str, native: Option<&str>) -> Option<Card> {
    let width = screen.lines().map(UnicodeWidthStr::width).max()?;
    let rows = screen.lines().map(str::trim).collect::<Vec<_>>();
    let rows = &rows[..=rows.iter().rposition(|s| !s.is_empty())?];
    match source {
        "pi" => pi(rows, width),
        "cc101" => claude(rows, native, width),
        "codex" => codex(rows, native, width),
        _ => None,
    }
}
fn simple(title: &str, why: &str, command: (String, bool), yes: &str, no: &str) -> Option<Card> {
    if !safe(why) {
        return None;
    }
    Some(Card {
        view: json!({"kind":"approve","title":title,"why":why,"body":{"type":"command","text":command.0,"truncated":command.1},"cancellable":true,
            "options":[{"id":"once","label":yes,"role":"allow"},{"id":"deny","label":no,"role":"deny"}]}),
        keys: vec!["enter", "escape"],
        selected: 0,
    })
}
fn pi(rows: &[&str], width: usize) -> Option<Card> {
    let end = rows.iter().rposition(|l| bar(l, '─'))?;
    if rows.len() - end > 4 {
        return None;
    }
    let top = rows[..end].iter().rposition(|l| bar(l, '─'))?;
    let menu = &rows[top + 1..end];
    let title = "守卫拦截：是否仅允许这一次操作？";
    if menu.get(..3)? != ["", title, "Agent 的用途说明："] {
        return None;
    }
    let purpose = menu[3..].iter().position(|s| s.is_empty())? + 3;
    let why = menu[3..purpose].join("\n");
    if menu.get(purpose + 1) != Some(&"工具：bash") || menu.get(purpose + 3) != Some(&"操作内容：")
    {
        return None;
    }
    let cwd = menu.get(purpose + 2)?.strip_prefix("工作目录：")?;
    if !cwd.starts_with('/') || !safe(cwd) {
        return None;
    }
    let split = menu.iter().position(|s| *s == "拦截原因：")?;
    let last = menu
        .iter()
        .position(|s| *s == "批准后插件立即执行上述操作并返回结果；取消或拒绝则不执行。")?;
    if split <= purpose + 5
        || last <= split + 2
        || !menu[split - 1].is_empty()
        || !menu[last - 1].is_empty()
    {
        return None;
    }
    if menu[last + 1..]
        != [
            "",
            "→ Yes",
            "No",
            "",
            "↑↓ navigate  enter select  escape/ctrl+c cancel",
            "",
        ]
    {
        return None;
    }
    let command = menu[purpose + 4..split - 1].join("\n");
    let reason = menu[split + 1..last - 1].join("\n");
    let mut card = simple(
        title,
        &format!("{why}\n拦截原因：{reason}"),
        body(&command, None, width)?,
        "Yes",
        "No",
    )?;
    card.view["cwd"] = cwd.into();
    Some(card)
}
fn claude(rows: &[&str], native: Option<&str>, width: usize) -> Option<Card> {
    let top = rows.iter().rposition(|l| bar(l, '─'))?;
    let dialog = &rows[top + 1..];
    if dialog.first()? != &"Bash command" {
        return None;
    }
    let begin = dialog.iter().position(|l| bar(l, '╌'))?;
    let end = dialog.iter().rposition(|l| bar(l, '╌'))?;
    if end <= begin + 1 {
        return None;
    }
    let question = dialog
        .iter()
        .rposition(|l| *l == "Do you want to proceed?")?;
    if question <= end {
        return None;
    }
    let options = &dialog[question + 1..];
    if options.len() != 4
        || options[..3] != ["❯ 1. Yes", "2. No", ""]
        || !options[3].ends_with(" · esc to cancel")
        || !options[3].starts_with("tab to amend · ")
    {
        return None;
    }
    let command = dialog[begin + 1..end].join("\n");
    let why = dialog[1..begin]
        .iter()
        .chain(&dialog[end + 1..question])
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    simple(
        "Bash command",
        &why,
        body(&command, native, width)?,
        "Yes",
        "No",
    )
}
fn codex(rows: &[&str], native: Option<&str>, width: usize) -> Option<Card> {
    let title = "Would you like to run the following command?";
    let start = rows.iter().rposition(|s| *s == title)?;
    let dialog = &rows[start + 1..];
    if dialog.last()? != &"Press enter to confirm or esc to cancel" {
        return None;
    }
    let marker = dialog.iter().position(|s| s.starts_with("$ "))?;
    let mut intro = dialog[..marker].iter().copied().filter(|s| !s.is_empty());
    let first = intro.next()?;
    let why = if first == "Environment: local" {
        intro.next()?
    } else {
        first
    };
    let why = why.strip_prefix("Reason: ")?;
    if intro.next().is_some() {
        return None;
    }
    let first = dialog.iter().position(|s| *s == "› 1. Yes, proceed (y)")?;
    if first <= marker {
        return None;
    }
    let cmd = dialog[marker..first].join("\n");
    let cmd = cmd.trim_end().strip_prefix("$ ")?;
    let choices = &dialog[first + 1..dialog.len() - 1];
    let no = "No, and tell Codex what to do differently (esc)";
    let mut card = simple(
        title,
        why,
        body(cmd, native, width)?,
        "Yes, proceed (y)",
        no,
    )?;
    match choices {
        [deny, ""] if deny.strip_prefix("2. ") == Some(no) => (),
        [persistent, deny, ""] if deny.strip_prefix("3. ") == Some(no) => {
            let label = persistent.strip_prefix("2. ")?;
            if !label.starts_with("Yes, and don't ask again for commands that start with \x60")
                || !label.ends_with("\x60 (p)")
                || label.contains('…')
            {
                return None;
            }
            card.view["options"].as_array_mut()?.insert(
                1,
                json!({"id":"remember","label":label,"role":"allow","risky":true}),
            );
            card.keys.insert(1, "p");
        }
        _ => return None,
    }
    Some(card)
}
