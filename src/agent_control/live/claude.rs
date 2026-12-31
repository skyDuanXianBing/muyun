use super::{choice, Action, ComposerFrame, Method, Result, Value};
use serde_json::json;

// Order observed on the cc101 wrapper. Never use the order as evidence:
// the editor and the exact next indicator must be present after each key.
const MODES: [(&str, &str, &str); 5] = [
    ("bypassPermissions", "⏵⏵ bypass permissions on", "绕过审批"),
    ("auto", "⏵⏵ auto mode on", "自动"),
    ("manual", "⏸ manual mode on", "手动"),
    ("acceptEdits", "⏵⏵ accept edits on", "接受编辑"),
    ("plan", "⏸ plan mode on", "计划"),
];
const LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const CHANGED: &str = "option_gone";
#[derive(Debug)]
enum Stage {
    Start,
    Mode(usize),
    Command,
    Menu(Option<picker::Expected>),
    Applied {
        previous: String,
        model: String,
        effort: String,
        answered: bool,
    },
    CancelMenu(String),
    Cancelled(String),
}
#[cfg(test)]
mod tests;

pub(super) struct Claude {
    stage: Stage,
    checking: u8,
    pub(super) reread: bool,
    recorded: bool,
    foreground: (u32, u64),
}

fn mode(screen: &str) -> Option<usize> {
    let row = screen
        .lines()
        .rev()
        .take(4)
        .take_while(|l| !l.trim().starts_with("───"))
        .find(|r| r.trim_start().starts_with(['⏵', '⏸']))?
        .trim_start();
    MODES.iter().position(|(_, s, _)| {
        row.strip_prefix(s)
            .is_some_and(|v| v.is_empty() || v.starts_with(' '))
    })
}
mod picker;
use picker::menu;

fn alias(controls: &Value, text: &str) -> Option<String> {
    let name = full_name(text)?;
    let mut matches = controls["model"]["options"]
        .as_array()?
        .iter()
        .filter(|o| o["label"] == name);
    let m = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some(m["id"].as_str()?.into())
}
fn full_name(row: &str) -> Option<String> {
    let row = row
        .strip_prefix("Default (recommended)")
        .unwrap_or(row)
        .trim_start()
        .trim_start_matches('✔');
    let mut f = row.split_whitespace();
    let name = f.next()?;
    let version = f.next()?;
    if !name.bytes().all(|b| b.is_ascii_alphabetic())
        || !version
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(format!("{name} {version}"))
}
fn rereads(screen: &str, model: &str) -> bool {
    let Some((_, dialog)) = screen.rsplit_once("───\n") else {
        return false;
    };
    let rows = dialog
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    rows==["Switch model?","Your next response will be slower and use more tokens",
        &format!("This conversation is cached for the current model. Switching to {model} means the full history gets re-read."),
        &format!("❯ 1. Yes, switch to {model}"),"2. No, go back","enter to confirm · esc to cancel"]
}
// Inspect only the active dialog, never a transcript quoting a prior one.
// A purchase/upgrade/login or change to the global default needs the human
// in the actual terminal. Nothing from this screen enters the API.
fn dialog(screen: &str) -> Option<(&str, &str)> {
    let (_, tail) = screen.rsplit_once("───\n")?;
    let mut lines = tail.lines().map(str::trim).filter(|s| !s.is_empty());
    let title = lines.next()?;
    let footer = lines.next_back()?;
    if !(footer.ends_with("esc to cancel") || footer.ends_with("esc to go back"))
        || title == "Select model"
    {
        return None;
    }
    Some((title, tail))
}
pub(crate) fn model_choice(screen: &str) -> bool {
    let Some((_, tail)) = dialog(screen) else {
        return false;
    };
    let lower = tail.to_ascii_lowercase();
    [
        "usage credits",
        "upgrade",
        "sign in",
        "log in",
        "login",
        "purchase",
        "payment",
        "billing",
        "set as default",
        "save as default",
        "global default",
        "default for new sessions",
        "pay as you go",
    ]
    .iter()
    .any(|s| lower.contains(s))
}
fn dialog_reason(screen: &str, model: &str) -> Option<&'static str> {
    let (title, tail) = dialog(screen)?;
    if title == format!("Switch to {model}?")
        && tail.contains("Checking usage credits")
        && !tail.contains("enter to confirm")
    {
        return Some("checking");
    }
    if model_choice(screen) {
        return Some("needs_choice");
    }
    Some("unexpected_dialog")
}
fn receipt(screen: &str) -> Option<&str> {
    let mut lines = screen.lines().rev();
    for _ in 0..2 {
        lines.find(|s| s.trim().starts_with("───"))?;
    }
    let text = lines
        .find(|s| !s.trim().is_empty())?
        .trim_start()
        .strip_prefix('⎿')?
        .trim();
    (lines.find(|s| !s.trim().is_empty())?.trim() == "❯ /model").then_some(text)
}
fn current(screen: &str, controls: &mut Value) {
    if let Some(word) = screen.lines().rev().take(3).find_map(|s| {
        s.trim_end()
            .strip_suffix(" · /effort")?
            .split_whitespace()
            .last()
    }) {
        if LEVELS.contains(&word) {
            controls["effort"]["current"] = json!(word)
        }
    }
    let mut rows = screen
        .lines()
        .rev()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .peekable();
    while let Some(row) = rows.next() {
        let text = if let Some(banner) = row.strip_prefix("▝▜██████▀") {
            banner.trim_start()
        } else if rows.peek() == Some(&"❯ /model") {
            let Some(result) = row.strip_prefix('⎿').map(str::trim_start) else {
                continue;
            };
            let Some(value) = result
                .strip_prefix("Set model to ")
                .or_else(|| result.strip_prefix("Kept model as "))
            else {
                continue;
            };
            value
        } else {
            continue;
        };
        let Some(id) = alias(controls, text) else {
            return;
        };
        controls["model"]["current"] = json!(id);
        if let Some(level) = text
            .split_once(" with ")
            .and_then(|(_, s)| s.split_once(" effort"))
            .map(|(v, _)| v)
            .filter(|v| LEVELS.contains(v))
        {
            controls["effort"]["current"] = json!(level);
        }
        return;
    }
}

// Remember only a verified active (checked) row or successful receipt,
// never an uncommitted highlight. Cache exact versions, not rolling aliases.
type Choices = std::collections::HashMap<(u32, u64), (String, Option<String>)>;
static VERIFIED: std::sync::LazyLock<std::sync::Mutex<Choices>> =
    std::sync::LazyLock::new(std::sync::Mutex::default);

// Only the current editor and its active completion count. History can
// contain an earlier /model echo. Never use another selected slash command.
fn selected_command(frame: &ComposerFrame) -> Result<()> {
    let lines: Vec<_> = frame.plain.lines().collect();
    let y = usize::from(frame.cursor.y);
    if y == 0
        || !lines
            .get(y - 1)
            .is_some_and(|r| r.trim().starts_with("───"))
    {
        return Err("command_top_rule");
    }
    if !lines
        .get(y + 1)
        .is_some_and(|r| r.trim().starts_with("───"))
    {
        return Err("command_bottom_rule");
    }
    let row = lines
        .get(y)
        .and_then(|r| r.trim_start().strip_prefix('❯'))
        .ok_or("command_cursor")?;
    if row.trim().is_empty() {
        return Err("command_not_painted");
    }
    if row.trim() != "/model" {
        return Err("command_echo");
    }
    let mut rows = lines
        .iter()
        .skip(y + 2)
        .take(4)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let selected = rows
        .next()
        .ok_or("completion_missing")?
        .strip_prefix("❯ ")
        .ok_or("completion_highlight")?
        .trim_start();
    let desc = selected
        .strip_prefix("/model ")
        .ok_or("completion_other")?
        .trim_start();
    if desc == "Switch model"
        || desc.starts_with("Switch model (currently ")
        || (desc == "Switch"
            && rows
                .next()
                .is_some_and(|s| s == "model" || s.starts_with("model (currently ")))
    {
        return Ok(());
    }
    Err("completion_description")
}

// A clipped picker is sufficient to cancel, never to pick an item. Check
// both ends even when the native UI wraps its help across several lines.
fn cancellable(screen: &str) -> bool {
    let Some((_, body)) = screen.rsplit_once("───\n") else {
        return false;
    };
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.starts_with("Select model Your pick is the default for new sessions. ")
        && flat.ends_with("s to use this session only · enter to save · esc to cancel")
        && flat.contains(" effort ")
        && flat.contains("←/→ to adjust")
        && flat.matches("❯ ").count() == 1
        && flat.contains('✔')
        && ![
            "trust",
            "login",
            "sign in",
            "buy credits",
            "upgrade",
            "usage credits",
            "update available",
        ]
        .iter()
        .any(|s| flat.to_ascii_lowercase().contains(s))
}

impl Claude {
    pub(super) fn phase(&self) -> &'static str {
        match self.stage {
            Stage::Start => "start",
            Stage::Command => "command",
            Stage::Menu(_) => "picker",
            Stage::Mode(_) => "mode",
            Stage::Applied { .. } => "receipt",
            Stage::CancelMenu(..) | Stage::Cancelled(..) => "cancel",
        }
    }
    pub(super) fn can_cancel(&self, screen: &str) -> bool {
        matches!(self.stage, Stage::Menu(_)) && (menu(screen).is_some() || cancellable(screen))
    }
    fn remember(&self, name: &str, level: Option<&str>) {
        if let Ok(mut cache) = VERIFIED.lock() {
            if cache.len() >= 128 {
                cache.clear()
            }
            cache.insert(self.foreground, (name.to_owned(), level.map(str::to_owned)));
        }
    }
    pub(super) fn new(
        c: &mut Value,
        foreground: (u32, u64),
        catalog: &crate::agent_control::catalog::Catalog,
        record: Option<crate::history::delivery::PanelSetting>,
    ) -> Self {
        if let Ok(cache) = VERIFIED.lock() {
            if let Some((model, effort)) = cache.get(&foreground) {
                if let Some(id) = alias(c, model) {
                    c["model"]["current"] = json!(id);
                    if let Some(e) = effort {
                        c["effort"]["current"] = json!(e)
                    }
                }
            }
        }
        c["mode"] = json!({"settable":true,"options":MODES.iter().enumerate().map(|(i,(id,_,label))|json!({"id":id,"label":label,"risky":i==0||i==1||i==3})).collect::<Vec<_>>()});
        let mut instance = Self {
            stage: Stage::Start,
            checking: 0,
            reread: false,
            foreground,
            recorded: false,
        };
        if let Some((name, level)) = record {
            let mut models = catalog.0.iter().filter(|m| {
                m.resolved.as_deref() == Some(name.as_str())
                    || m.label.as_deref() == Some(name.as_str())
            });
            if let (Some(model), None) = (models.next(), models.next()) {
                instance.recorded = true;
                if c["model"]["current"] != model.id || model.efforts.is_empty() {
                    if let Some(p) = c["effort"].as_object_mut() {
                        p.remove("current");
                    }
                }
                c["model"]["current"] = json!(model.id);
                if let Some((source, level)) = level {
                    let same = model.resolved.as_ref() == Some(&source)
                        || model.label.as_ref() == Some(&source);
                    // A newer, successfully verified picker can be more
                    // recent than a fallback from before a model-only echo.
                    if same
                        && model.efforts.contains(&level)
                        && (source == name || !c["effort"]["current"].is_string())
                    {
                        c["effort"]["current"] = json!(level);
                    }
                }
                if let Some(label) = &model.label {
                    instance.remember(label, c["effort"]["current"].as_str());
                }
            }
        }
        instance
    }
    pub(super) fn step(
        &mut self,
        method: &Method,
        frame: &ComposerFrame,
        empty: bool,
        c: &mut Value,
    ) -> Result<Action> {
        let screen = &frame.plain;
        let here = mode(screen);
        if let Some(i) = here {
            // A transition may have to pass through a less restrictive mode.
            // Never enter that state, even transiently, without confirmation.
            if let Some(list) = c["mode"]["options"].as_array_mut() {
                for (target, item) in list.iter_mut().enumerate() {
                    let count = (target + MODES.len() - i) % MODES.len();
                    if (1..=count).any(|n| matches!((i + n) % MODES.len(), 0 | 1 | 3)) {
                        item["risky"] = json!(true);
                    }
                }
            }
        }
        if let Some(i) = here {
            c["mode"]["current"] = json!(MODES[i].0)
        }
        if !model_choice(screen) && (!self.recorded || receipt(screen).is_some()) {
            current(screen, c);
        }
        let Method::TranscriptControl(p) = method else {
            if here.is_none() {
                c.as_object_mut().ok_or(CHANGED)?.remove("mode");
            }
            return Ok(Action::Done);
        };
        let (key, id) = choice(p)?;
        match &self.stage {
            Stage::Start | Stage::Mode(_) if key == "mode" => {
                let i = here.ok_or(CHANGED)?;
                if !empty || matches!(self.stage,Stage::Mode(expected) if i!=expected) {
                    return Err(CHANGED);
                }
                if MODES[i].0 == id {
                    return Ok(Action::Done);
                }
                if !p.confirm
                    && c["mode"]["options"].as_array().is_some_and(|opts| {
                        opts.iter().any(|v| v["id"] == id && v["risky"] == true)
                    })
                {
                    return Err("needs_confirm");
                }
                let next = (i + 1) % MODES.len();
                self.stage = Stage::Mode(next);
                Ok(Action::Key("shift+tab"))
            }
            Stage::Start => {
                self.stage = Stage::Command;
                Ok(Action::Text("/model".into()))
            }
            Stage::Command => {
                selected_command(frame)?;
                self.stage = Stage::Menu(None);
                Ok(Action::Key("enter"))
            }
            Stage::Menu(expected) => {
                let m = menu(screen).ok_or("picker_layout")?;
                let (next, action) = m.decide(expected.as_ref(), c, key, id)?;
                if expected.is_none() {
                    // decide() proved that the checked row and cursor agree.
                    // A subsequent billing dialog can cover all the receipts.
                    let name = full_name(m.rows[m.selected]).ok_or(CHANGED)?;
                    self.remember(&name, m.level.map(|i| LEVELS[i]));
                }
                self.stage = next;
                Ok(action)
            }
            Stage::Applied {
                previous,
                model,
                effort,
                answered,
            } => {
                if key == "model" && previous != model && rereads(screen, model) {
                    if *answered {
                        return Err("receipt_redraw");
                    }
                    // Only this exact six-line, target-specific cache
                    // warning with Yes highlighted can consume Enter.
                    self.reread = true;
                    self.stage = Stage::Applied {
                        previous: previous.clone(),
                        model: model.clone(),
                        effort: effort.clone(),
                        answered: true,
                    };
                    return Ok(Action::Key("enter"));
                }
                if let Some(reason) = dialog_reason(screen, model) {
                    if reason == "checking" && self.checking < 10 {
                        self.checking += 1;
                        return Ok(Action::Wait);
                    }
                    if matches!(reason, "needs_choice" | "checking") {
                        return Ok(Action::NeedsChoice);
                    }
                    self.stage = Stage::CancelMenu(previous.clone());
                    return Ok(Action::Cancel(reason));
                }
                let text = receipt(screen).ok_or("receipt_missing")?;
                let prefix = format!("Set model to {model} for this session only");
                let suffix = text.strip_prefix(&prefix).ok_or("receipt_target")?;
                if !empty || (!suffix.is_empty() && suffix != format!(" with {effort} effort")) {
                    return Err("receipt_effort_or_editor");
                }
                c["model"]["current"] = json!(alias(c, model).ok_or(CHANGED)?);
                // The footer may omit a model's default level. Use the
                // level read from that very row before committing.
                if !effort.is_empty() {
                    c["effort"]["current"] = json!(effort);
                } else if let Some(picker) = c["effort"].as_object_mut() {
                    picker.remove("current");
                }
                if key == "effort" && (suffix.is_empty() || c["effort"]["current"] != id) {
                    return Err(CHANGED);
                }
                self.remember(model, (!effort.is_empty()).then_some(effort.as_str()));
                Ok(Action::Done)
            }
            Stage::CancelMenu(previous) => {
                if empty && receipt(screen) == Some(format!("Kept model as {previous}").as_str()) {
                    return Ok(Action::Unchanged(true));
                }
                let m = menu(screen).ok_or(CHANGED)?;
                let marked = m.rows[m.selected];
                if !marked.contains('✔') || full_name(marked).as_ref() != Some(previous) {
                    return Err(CHANGED);
                }
                self.stage = Stage::Cancelled(previous.clone());
                Ok(Action::Key("escape"))
            }
            Stage::Cancelled(previous) => {
                if !empty || receipt(screen) != Some(format!("Kept model as {previous}").as_str()) {
                    return Err(CHANGED);
                }
                Ok(Action::Unchanged(true))
            }
            _ => Err(CHANGED),
        }
    }
}
