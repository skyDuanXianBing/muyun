//! The existing Pi integration reports state but does not accept commands.
//! The exact built-in forms use setModel / setThinkingLevel with persist=false.
//! Never navigate the separate selector that can write global preferences.
use super::{choice, Action, ComposerFrame, Method, Result, Value};
use serde_json::json;

const CHANGED: &str = "option_gone";

pub(super) enum Pi {
    Start,
    Enter(String),
    Applied,
    Verify,
}

fn footer(screen: &str) -> Option<(String, &str)> {
    let (_, tail) = screen.rsplit_once("───\n")?;
    for row in tail.lines().take(4) {
        let Some((prefix, level)) = row.trim().rsplit_once(" • ") else {
            continue;
        };
        let Some((_, name)) = prefix.rsplit_once('(') else {
            continue;
        };
        let Some((provider, id)) = name.split_once(") ") else {
            continue;
        };
        if id.contains(' ') || provider.contains(' ') || provider.is_empty() || id.is_empty() {
            continue;
        }
        if !["off", "minimal", "low", "medium", "high", "xhigh", "max"].contains(&level) {
            continue;
        }
        return Some((format!("{provider}/{id}"), level));
    }
    None
}
fn footer_window(screen: &str) -> Option<u64> {
    let (_, tail) = screen.rsplit_once("───\n")?;
    // Only a Pi stats token on the active status line, never a transcript
    // percentage or the command text. Pi formats k/M with at most one decimal.
    let mut sizes = tail
        .lines()
        .take(4)
        .filter(|line| line.contains('↑') || line.contains('↓') || line.contains(" • "))
        .flat_map(str::split_whitespace)
        .filter_map(|word| {
            let (pct, size) = word.split_once("%/")?;
            if !pct
                .parse::<f64>()
                .ok()
                .is_some_and(|v| (0.0..=100.0).contains(&v))
            {
                return None;
            }
            let (num, factor) = if let Some(s) = size.strip_suffix('k') {
                (s, 1000)
            } else if let Some(s) = size.strip_suffix('M') {
                (s, 1_000_000)
            } else {
                (size, 1)
            };
            let (whole, frac) = num.split_once('.').unwrap_or((num, "0"));
            if !whole.bytes().all(|b| b.is_ascii_digit())
                || frac.len() != 1
                || !frac.as_bytes()[0].is_ascii_digit()
                || (factor == 1 && num.contains('.'))
            {
                return None;
            }
            let total = whole
                .parse::<u64>()
                .ok()?
                .checked_mul(factor)?
                .checked_add(u64::from(frac.as_bytes()[0] - b'0') * (factor / 10))?;
            (1..=9_007_199_254_740_991)
                .contains(&total)
                .then_some(total)
        });
    let total = sizes.next()?;
    sizes.next().is_none().then_some(total)
}

pub(super) fn set_window(
    screen: &str,
    catalog: &crate::agent_control::catalog::Catalog,
    c: &mut Value,
) {
    if let Some(map) = c.as_object_mut() {
        map.remove("contextWindow");
    }
    let exact = footer(screen).and_then(|(id, _)| {
        let mut matches = catalog.0.iter().filter(|m| m.id == id);
        let value = matches.next()?.context_window?;
        matches.next().is_none().then_some(value)
    });
    let displayed = footer_window(screen);
    if let Some(total) = exact.filter(|n| displayed.is_none_or(|d| n.abs_diff(d) <= d / 20)) {
        c["contextWindow"] = json!({"total":total});
    } else if let Some(total) = displayed {
        c["contextWindow"] = json!({"total":total,"approximate":true});
    }
}

pub(crate) fn image_allowed(screen: &str, models: &[String]) -> bool {
    footer(screen).is_some_and(|(id, _)| models.contains(&id))
}
fn picker<'a>(c: &'a Value, id: &str) -> Option<&'a Value> {
    c["model"]["options"]
        .as_array()?
        .iter()
        .find(|v| v["id"] == id)
}
fn editor(screen: &str) -> Option<(&str, &str)> {
    let mut lines = screen.lines().rev();
    let mut footer = None;
    for row in lines.by_ref().take(10) {
        if row.starts_with("───") {
            let body = lines.next()?.trim_end();
            if !lines.next()?.starts_with("───") {
                return None;
            }
            return Some((body, footer.unwrap_or("")));
        }
        if !row.trim().is_empty() {
            footer = Some(row.trim())
        }
    }
    None
}

impl Pi {
    pub(super) fn step(
        &mut self,
        method: &Method,
        f: &ComposerFrame,
        empty: bool,
        c: &mut Value,
    ) -> Result<Action> {
        let screen = &f.plain;
        let now = footer(screen);
        for key in ["model", "effort"] {
            if let Some(picker) = c.get_mut(key).and_then(Value::as_object_mut) {
                picker.remove("current");
            }
        }
        if let Some((model, level)) = &now {
            if picker(c, model).is_some() {
                c["model"]["current"] = json!(model)
            }
            if c["effort"]["options"]
                .as_array()
                .is_some_and(|list| list.iter().any(|v| v["id"] == *level))
            {
                c["effort"]["current"] = json!(level)
            }
        }
        c["can"]["attach"] = json!(now
            .as_ref()
            .and_then(|(model, _)| picker(c, model))
            .is_some_and(|m| m["imageInput"] == true));
        let Method::TranscriptControl(p) = method else {
            return Ok(Action::Done);
        };
        let (kind, id) = choice(p)?;
        let (active, _) = now.ok_or(CHANGED)?;
        let cmd = if kind == "model" {
            format!("/model {id}")
        } else {
            if !picker(c, &active)
                .and_then(|m| m["efforts"].as_array())
                .is_some_and(|levels| levels.iter().any(|level| level == id))
            {
                return Err(CHANGED);
            }
            format!("/thinking {id}")
        };
        match self {
            Self::Start => {
                if c[kind]["current"] == id && empty {
                    return Ok(Action::Done);
                }
                if !empty || cmd.len() + 1 >= f.cols as usize {
                    return Err("unsupported");
                }
                *self = Self::Enter(active);
                Ok(Action::Text(cmd))
            }
            Self::Enter(previous) => {
                let (body, hint) = editor(screen).ok_or(CHANGED)?;
                if body != cmd || *previous != active {
                    return Err(CHANGED);
                }
                if let Some(selected) = hint.strip_prefix("→ ") {
                    let exact = if kind == "model" {
                        let (provider, model) = id.split_once('/').ok_or(CHANGED)?;
                        selected.split_whitespace().eq([model, provider])
                    } else {
                        selected.trim() == id
                    };
                    if !exact {
                        return Err(CHANGED);
                    }
                    // The first Enter accepts only this exact suggestion.
                    // A second Enter is never sent if the menu remains.
                    *self = Self::Applied;
                    return Ok(Action::Key("enter"));
                }
                if hint.starts_with(['→', '❯', '›', '↑', '↓']) {
                    return Err(CHANGED);
                }
                *self = Self::Verify;
                Ok(Action::Key("enter"))
            }
            Self::Applied => {
                if !empty {
                    let (body, hint) = editor(screen).ok_or(CHANGED)?;
                    if body != cmd || hint.starts_with(['→', '❯', '›', '↑', '↓']) {
                        return Err(CHANGED);
                    }
                    *self = Self::Verify;
                    return Ok(Action::Key("enter"));
                }
                verify(c, kind, id)
            }
            Self::Verify if empty => verify(c, kind, id),
            _ => Err(CHANGED),
        }
    }
}
fn verify(c: &Value, kind: &str, id: &str) -> Result<Action> {
    if c[kind]["current"] != id {
        return Err(CHANGED);
    }
    Ok(Action::Done)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pi_context_uses_verified_model_and_falls_back_to_the_current_footer_only() {
        let cat = crate::agent_control::catalog::pi(
            br#"[{"provider":"demo","model":"x","efforts":[],"contextWindow":429999}]"#,
        )
        .unwrap();
        let mut c = json!({});
        for (footer, expected) in [
            (
                "↑4k 3.8%/430k (auto)   (demo) x • high",
                json!({"total":429999}),
            ),
            (
                "↑4k 3.8%/430k (other) x • high",
                json!({"total":430000,"approximate":true}),
            ),
            (
                "↑4k 3.8%/1.2M (demo) x • high",
                json!({"total":1200000,"approximate":true}),
            ),
            ("↑4k 3.8%/430k", json!({"total":430000,"approximate":true})),
            ("(demo) x • high", json!({"total":429999})),
            ("no metadata", Value::Null),
        ] {
            set_window(
                &format!("↑1k 99%/100k (demo) x • high\n──────\n\n──────\n{footer}"),
                &cat,
                &mut c,
            );
            assert_eq!(c["contextWindow"], expected);
        }
    }
    #[test]
    fn active_vision_requires_same_provider_and_exact_model() {
        let screen = "──────\n\n──────\n10% (home) example • low";
        assert!(image_allowed(screen, &["home/example".into()]));
        assert!(!image_allowed(screen, &["other/example".into()]));
        assert!(!image_allowed("no active footer", &["home/example".into()]));
    }
    #[test]
    fn only_the_active_footer_and_exact_single_line_are_eligible() {
        let screen =
            "(example) other • high\n──────\n/thinking low\n──────\n→ low\n(home) demo • medium\n";
        assert_eq!(footer(screen), Some(("home/demo".into(), "medium")));
        assert_eq!(editor(screen), Some(("/thinking low", "→ low")));
        assert_eq!(
            footer("old (p) model • high\n──────\n\n──────\nstatus"),
            None
        );
        assert!(editor("──────\n/other\n/thinking low\n──────\n→ low").is_none());
    }
}
