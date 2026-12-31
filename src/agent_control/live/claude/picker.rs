//! Row numbers change when an older model is active. Match full labels,
//! including versions. The disclosure row has a cursor position but no id.
use super::{alias, full_name, Action, Result, Stage, Value, LEVELS};

#[derive(Debug)]
pub(super) struct Expected {
    row: usize,
    level: Option<usize>,
    expanded: bool,
}

pub(super) struct Menu<'a> {
    pub rows: Vec<&'a str>,
    pub selected: usize,
    pub level: Option<usize>,
    more: Option<usize>,
    expanded: bool,
}
pub(super) fn menu(screen: &str) -> Option<Menu<'_>> {
    let (_, body) = screen.rsplit_once("───\n")?;
    let mut lines = body.lines().map(str::trim).filter(|s| !s.is_empty());
    if lines.next()? != "Select model"
        || !lines
            .next()?
            .starts_with("Your pick is the default for new sessions.")
    {
        return None;
    }
    let keys = lines.next_back()?;
    let mut rows = Vec::new();
    let mut more = None;
    let mut expanded = false;
    let mut selected = None;
    let mut level = None;
    let mut has_effort_line = false;
    let mut n = 0usize;
    let mut notice = false;
    for line in lines {
        if has_effort_line {
            if !notice && level.is_some_and(|i|LEVELS[i]=="max")
                && line=="May use excessive tokens resulting in long response times or overthinking. Use sparingly for the hardest tasks."{
                notice=true;
                continue;
            }
            return None;
        }
        let row = if let Some(row) = line.strip_prefix('❯') {
            if selected.replace(rows.len()).is_some() {
                return None;
            }
            row.trim_start()
        } else {
            line
        };
        if let Some(title) = row.strip_prefix(['▸', '▾']) {
            if title.trim() != "More models" || more.replace(rows.len()).is_some() {
                return None;
            }
            expanded = row.starts_with('▾');
            rows.push("");
        } else if row.ends_with("←/→ to adjust") && row.contains(" effort") {
            let word = row.split_whitespace().nth(1)?;
            level = Some(LEVELS.iter().position(|s| word.eq_ignore_ascii_case(s))?);
            has_effort_line = true;
        } else if row.contains(" Effort not supported for ") {
            has_effort_line = true;
        } else {
            let (num, name) = row.split_once('.')?;
            n += 1;
            if num.parse::<usize>().ok()? != n || more.is_some() && !expanded {
                return None;
            }
            rows.push(name.trim_start());
        }
    }
    let selected = selected.filter(|&i| i < rows.len())?;
    if Some(selected) == more {
        let suffix = if expanded {
            "enter to collapse · esc to cancel"
        } else {
            "enter to expand · esc to cancel"
        };
        if has_effort_line || !keys.ends_with(suffix) {
            return None;
        }
    } else if !has_effort_line
        || !keys.ends_with("s to use this session only · enter to save · esc to cancel")
    {
        return None;
    }
    Some(Menu {
        rows,
        selected,
        level,
        more,
        expanded,
    })
}

impl Menu<'_> {
    pub(super) fn decide(
        &self,
        expected: Option<&Expected>,
        c: &Value,
        key: &str,
        id: &str,
    ) -> Result<(Stage, Action)> {
        if expected.is_some_and(|e| {
            e.row != self.selected
                || e.expanded != self.expanded
                || e.level.is_some() && e.level != self.level
        }) {
            return Err("picker_highlight");
        }
        let mut marked = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.contains('✔'));
        let (initial, active) = marked.next().ok_or("picker_no_current")?;
        if marked.next().is_some() || expected.is_none() && initial != self.selected {
            return Err("picker_current");
        }
        let previous = full_name(active).ok_or("picker_current")?;
        let current = alias(c, active).ok_or("picker_current")?;
        let wanted = if key == "model" { id } else { &current };
        let option = c["model"]["options"]
            .as_array()
            .and_then(|v| v.iter().find(|v| v["id"] == wanted))
            .ok_or("picker_option")?;
        let step = |row, level, expanded, button| {
            Ok((
                Stage::Menu(Some(Expected {
                    row,
                    level,
                    expanded,
                })),
                Action::Key(button),
            ))
        };
        let mut matches = self.rows.iter().enumerate().filter(|(_, row)| {
            !row.starts_with("Default (recommended)") && alias(c, row).as_deref() == Some(wanted)
        });
        let destination = if key == "effort" {
            initial
        } else if let Some((i, _)) = matches.next() {
            if matches.next().is_some() {
                return Err("picker_ambiguous");
            }
            i
        } else if !self.expanded && option["group"] == "More models" {
            let i = self.more.ok_or("picker_no_more")?;
            if self.selected == i {
                // The only Enter in this picker expands the verified
                // disclosure. A model row's Enter saves a global default.
                return step(i, None, true, "enter");
            }
            i
        } else {
            return Err("picker_option");
        };
        if destination != self.selected {
            if destination > self.selected {
                return step(self.selected + 1, None, self.expanded, "down");
            }
            return step(self.selected - 1, None, self.expanded, "up");
        }
        let model = full_name(self.rows[destination]).ok_or("picker_label")?;
        if alias(c, &model).as_deref() != Some(wanted) {
            return Err("picker_label");
        }
        let levels = option["efforts"].as_array().ok_or("picker_efforts")?;
        let effort = match self.level {
            None if levels.is_empty() && key == "model" => String::new(),
            Some(level) => {
                let at = levels
                    .iter()
                    .position(|s| *s == LEVELS[level])
                    .ok_or("picker_level")?;
                if key == "effort" && id != LEVELS[level] {
                    let to = levels.iter().position(|s| *s == id).ok_or("picker_level")?;
                    let next = if to > at { at + 1 } else { at - 1 };
                    let next_level = LEVELS
                        .iter()
                        .position(|s| levels[next] == *s)
                        .ok_or("picker_level")?;
                    return step(
                        destination,
                        Some(next_level),
                        self.expanded,
                        if to > at { "right" } else { "left" },
                    );
                }
                LEVELS[level].to_owned()
            }
            _ => return Err("picker_level"),
        };
        Ok((
            Stage::Applied {
                previous,
                model,
                effort,
                answered: false,
            },
            Action::Key("s"),
        ))
    }
}
