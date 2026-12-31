//! Navigate the CLI's model/effort picker, not a persistent config file.
//! A change is only applied after reopening both pickers and reading back
//! both (current) markers. Never send Enter to an "enter default" footer.
use super::{choice, Action, ComposerFrame, Method, Proof, Result, TranscriptSubmitParams, Value};
use serde_json::json;
use std::{collections::HashMap, sync::Mutex};

const UNKNOWN: &str = "option_gone";
const SESSION: &str = "enter default · s session · esc back";
const STICKY: &str = "enter session · esc back";
const BACK: &str = "enter select · esc back";
const LEVELS: [(&str, &str); 5] = [
    ("Low", "low"),
    ("Medium", "medium"),
    ("High", "high"),
    ("Extra high", "xhigh"),
    ("Persistent", "persistent"),
];

#[derive(Clone, Hash, PartialEq, Eq)]
struct Lease {
    session: String,
    terminal: String,
    foreground: (u32, u64),
}
// The input revision is still checked before writing. It is not the
// lifetime of a readout: a normal prompt must not clear the last setting.
type Pair = (String, String);
struct Seen {
    shown: Pair,
    record: Option<Pair>,
}
type Remembered = HashMap<Lease, Seen>;
static VERIFIED: std::sync::LazyLock<Mutex<Remembered>> = std::sync::LazyLock::new(Mutex::default);

enum Stage {
    Start,
    Command,
    Model(Option<usize>),
    Effort(Option<usize>),
    Reopen,
    Back,
    Close,
}
pub(super) struct Codex {
    lease: Lease,
    record: Option<Pair>,
    stage: Stage,
    model: String,
    effort: String,
    verify: bool,
    search_down: Option<bool>,
}

struct Menu<'a> {
    title: &'a str,
    footer: &'a str,
    items: Vec<(usize, &'a str)>,
    selected: usize,
    below: bool,
    above: bool,
}
impl<'a> Menu<'a> {
    fn parse(screen: &'a str) -> Option<Self> {
        let mut lines = screen
            .lines()
            .rev()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let footer = lines.next()?;
        if ![BACK, SESSION, STICKY].contains(&footer) {
            return None;
        }
        let mut items = vec![];
        let mut selected = None;
        let (mut above, mut below) = (false, false);
        for line in lines.take(20) {
            if matches!(line, "↑" | "↓") {
                above |= line == "↑";
                below |= line == "↓";
                continue;
            }
            if line == "Select Model and Effort" || line.starts_with("Select Reasoning Level for ")
            {
                if items.is_empty() {
                    return None;
                }
                return Some(Self {
                    title: line,
                    footer,
                    items,
                    selected: selected?,
                    above,
                    below,
                });
            }
            let marker = line.strip_prefix('›');
            let (number, label) = marker.unwrap_or(line).trim_start().split_once(". ")?;
            let index = number.parse::<usize>().ok()?;
            if index == 0
                || index > 512
                || items.last().is_some_and(|(last, _)| *last != index + 1)
                || marker.is_some() && selected.replace(index).is_some()
            {
                return None;
            }
            items.push((index, label.trim_start()));
        }
        None
    }
    fn row(&self) -> Option<&'a str> {
        self.items
            .iter()
            .find(|(n, _)| *n == self.selected)
            .map(|p| p.1)
    }
    fn direction(&self, to: usize) -> (Action, usize) {
        if to > self.selected {
            (Action::Key("down"), self.selected + 1)
        } else {
            (Action::Key("up"), self.selected - 1)
        }
    }
}
fn slug(title: &str) -> String {
    title.to_ascii_lowercase().replace(' ', "-")
}
fn name(row: &str) -> &str {
    row.split("  ")
        .next()
        .unwrap_or("")
        .trim_end_matches(" (current)")
}
fn level(row: &str) -> Option<&'static str> {
    LEVELS
        .iter()
        .find(|(name, _)| {
            row.strip_prefix(name)
                .is_some_and(|s| s.is_empty() || s.starts_with(' '))
        })
        .map(|v| v.1)
}
fn known(c: &Value, key: &str, id: &str) -> bool {
    c[key]["options"]
        .as_array()
        .is_some_and(|options| options.iter().any(|o| o["id"] == id))
}

fn session_key(footer: &str) -> Result<Action> {
    match footer {
        SESSION => Ok(Action::Key("s")),
        STICKY => Ok(Action::Key("enter")),
        _ => Err(UNKNOWN),
    }
}

fn show(c: &mut Value, pair: &Pair) {
    if known(c, "model", &pair.0) {
        c["model"]["current"] = json!(pair.0);
        if known(c, "effort", &pair.1) {
            c["effort"]["current"] = json!(pair.1)
        }
    }
}

// Only the first status line under the active bottom border is evidence.
// A quoted status bar in the transcript or the prompt is not a footer.
fn footer(screen: &str, c: &Value) -> Option<Pair> {
    let mut rows = screen.lines().rev().take(8);
    let mut status = None;
    for row in &mut rows {
        let row = row.trim();
        if row.starts_with("───") && row.chars().all(|s| s == '─') {
            return parse_status(status?, c);
        }
        if row.starts_with('›') {
            return parse_status(status?, c);
        }
        if !row.is_empty() {
            status = Some(row)
        }
    }
    None
}
fn parse_status(row: &str, c: &Value) -> Option<Pair> {
    let (left, _) = row
        .split_once(" · ")
        .or_else(|| row.strip_suffix(" ·").map(|s| (s, "")))
        .unwrap_or((row, ""));
    let left = left.strip_suffix(" fast").unwrap_or(left);
    let (name, effort) = if let Some(name) = left.strip_suffix(" extra high") {
        (name, "xhigh")
    } else {
        left.rsplit_once(' ')?
    };
    let level = effort.to_ascii_lowercase();
    if !known(c, "effort", &level) {
        return None;
    }
    let id = slug(name);
    let mut found = c["model"]["options"]
        .as_array()?
        .iter()
        .filter(|m| m["id"] == id || m["label"] == name);
    let model = found.next()?;
    if found.next().is_some() || !model["efforts"].as_array()?.iter().any(|v| *v == level) {
        return None;
    }
    Some((model["id"].as_str()?.to_owned(), level))
}
#[cfg(test)]
mod tests;
impl Codex {
    fn remember(&self, shown: Pair) -> Result<()> {
        let mut cache = VERIFIED.lock().map_err(|_| UNKNOWN)?;
        if cache.len() >= 128 {
            cache.clear()
        }
        cache.insert(
            self.lease.clone(),
            Seen {
                shown,
                record: self.record.clone(),
            },
        );
        Ok(())
    }
    pub(super) fn phase(&self) -> &'static str {
        match self.stage {
            Stage::Start => "start",
            Stage::Command => "command",
            Stage::Model(_) => "model",
            Stage::Effort(_) => "effort",
            Stage::Reopen => "receipt",
            Stage::Back | Stage::Close => "back",
        }
    }
    pub(super) fn can_cancel(&self, screen: &str) -> Option<&'static str> {
        if !matches!(self.stage, Stage::Model(_) | Stage::Effort(_) | Stage::Back) {
            return None;
        }
        let m = Menu::parse(screen)?;
        if m.title == "Select Model and Effort" && m.footer == BACK {
            Some("model")
        } else if m
            .title
            .strip_prefix("Select Reasoning Level for ")
            .is_some_and(|s| slug(s) == self.model)
            && matches!(m.footer, SESSION | STICKY)
        {
            Some("effort")
        } else {
            None
        }
    }
    pub(super) fn new(c: &mut Value, t: &TranscriptSubmitParams, proof: &Proof) -> Result<Self> {
        let lease = Lease {
            session: t.session_id.clone(),
            terminal: t.terminal_id.clone(),
            foreground: proof.foreground,
        };
        c.as_object_mut().ok_or(UNKNOWN)?.remove("mode");
        // "More reasoning…" opens a separate usage warning. Not a direct choice.
        let allowed = |id: &Value| LEVELS.iter().any(|v| id == v.1);
        if let Some(opts) = c["effort"]["options"].as_array_mut() {
            opts.retain(|o| allowed(&o["id"]))
        }
        if let Some(models) = c["model"]["options"].as_array_mut() {
            for model in models {
                if let Some(items) = model["efforts"].as_array_mut() {
                    items.retain(allowed)
                }
            }
        }
        let record = proof.codex_setting();
        let latest = VERIFIED
            .lock()
            .map_err(|_| UNKNOWN)?
            .get(&lease)
            .and_then(|v| (record.is_none() || v.record == record).then(|| v.shown.clone()));
        if let Some(pair) = latest.as_ref().or(record.as_ref()) {
            show(c, pair)
        }
        Ok(Self {
            stage: Stage::Start,
            model: String::new(),
            effort: String::new(),
            verify: false,
            search_down: None,
            lease,
            record,
        })
    }
    pub(super) fn step(
        &mut self,
        method: &Method,
        f: &ComposerFrame,
        empty: bool,
        c: &mut Value,
    ) -> Result<Action> {
        let Method::TranscriptControl(p) = method else {
            if let Some(pair) = footer(&f.plain, c).or_else(|| {
                Some((
                    c["model"]["current"].as_str()?.into(),
                    c["effort"]["current"].as_str()?.into(),
                ))
            }) {
                show(c, &pair);
                self.remember(pair)?;
            }
            return Ok(Action::Done);
        };
        let (kind, id) = choice(p)?;
        let screen = &f.plain;
        match self.stage {
            Stage::Start | Stage::Reopen => {
                if !empty {
                    return Err(UNKNOWN);
                }
                if !self.verify {
                    VERIFIED.lock().map_err(|_| UNKNOWN)?.remove(&self.lease);
                }
                self.stage = Stage::Command;
                Ok(Action::Text("/model".into()))
            }
            Stage::Command => {
                let lines: Vec<_> = screen.lines().map(str::trim).collect();
                let y = usize::from(f.cursor.y);
                if y < 2
                    || lines.get(y) != Some(&"› /model")
                    || !lines[y - 1].starts_with("───")
                    || !lines.get(y + 1).is_some_and(|s| s.starts_with("───"))
                    || !lines[y - 2].starts_with("› /model ")
                    || !lines[y - 2].contains("choose model and reasoning effort")
                {
                    return Err(UNKNOWN);
                }
                self.stage = Stage::Model(None);
                Ok(Action::Key("enter"))
            }
            Stage::Model(expected) => {
                let m = Menu::parse(screen).ok_or(UNKNOWN)?;
                let row = m.row().ok_or(UNKNOWN)?;
                if m.title != "Select Model and Effort"
                    || m.footer != BACK
                    || expected.is_some_and(|i| i != m.selected)
                    || expected.is_none() && !row.contains(" (current)")
                {
                    return Err(UNKNOWN);
                }
                let selected = slug(name(row));
                if !known(c, "model", &selected) {
                    return Err(UNKNOWN);
                }
                if self.verify && selected != self.model {
                    return Err(UNKNOWN);
                }
                if !self.verify && kind == "model" && selected != id {
                    let to = m
                        .items
                        .iter()
                        .find(|(_, s)| slug(name(s)) == id)
                        .map(|v| v.0)
                        .or(match (m.above, m.below) {
                            (_, true) if self.search_down != Some(false) => Some(513),
                            (true, _) if self.search_down != Some(true) => Some(0),
                            _ => None,
                        })
                        .ok_or(UNKNOWN)?;
                    let (key, next) = m.direction(to);
                    self.search_down = Some(next > m.selected);
                    self.stage = Stage::Model(Some(next));
                    return Ok(key);
                }
                self.model = selected;
                self.stage = Stage::Effort(None);
                Ok(Action::Key("enter"))
            }
            Stage::Effort(expected) => {
                let m = Menu::parse(screen).ok_or(UNKNOWN)?;
                if slug(
                    m.title
                        .strip_prefix("Select Reasoning Level for ")
                        .ok_or(UNKNOWN)?,
                ) != self.model
                    || expected.is_some_and(|i| i != m.selected)
                {
                    return Err(UNKNOWN);
                }
                let row = m.row().ok_or(UNKNOWN)?;
                let selected = level(row).ok_or(UNKNOWN)?;
                if self.verify {
                    if !row.contains(" (current)") || selected != self.effort {
                        return Err(UNKNOWN);
                    }
                    self.stage = Stage::Back;
                    return Ok(Action::Key("escape"));
                }
                if kind == "effort" && selected != id {
                    let to = m
                        .items
                        .iter()
                        .find(|(_, s)| level(s) == Some(id))
                        .map(|p| p.0)
                        .ok_or(UNKNOWN)?;
                    let (key, next) = m.direction(to);
                    self.stage = Stage::Effort(Some(next));
                    return Ok(key);
                }
                let key = session_key(m.footer)?;
                self.effort = selected.to_owned();
                self.verify = true;
                self.stage = Stage::Reopen;
                Ok(key)
            }
            Stage::Back => {
                let m = Menu::parse(screen).ok_or(UNKNOWN)?;
                let row = m.row().ok_or(UNKNOWN)?;
                if m.title != "Select Model and Effort"
                    || m.footer != BACK
                    || !row.contains(" (current)")
                    || slug(name(row)) != self.model
                {
                    return Err(UNKNOWN);
                }
                self.stage = Stage::Close;
                Ok(Action::Key("escape"))
            }
            Stage::Close => {
                if !empty {
                    return Err(UNKNOWN);
                }
                self.remember((self.model.clone(), self.effort.clone()))?;
                c["model"]["current"] = json!(self.model);
                c["effort"]["current"] = json!(self.effort);
                Ok(Action::Done)
            }
        }
    }
}
