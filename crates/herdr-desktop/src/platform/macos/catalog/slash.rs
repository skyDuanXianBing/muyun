//! Keep the same redirection rules for list projection and submit revalidation.
//! Never turn an unknown action into an ordinary, sendable command.
use super::{controls::fields, json, string, Value};

pub(super) fn project(row: &Value) -> Option<Value> {
    string(row, "id", 256).ok()?;
    string(row, "name", 512).ok()?;
    let insert = string(row, "insert", 1024).ok()?.trim_end();
    if !matches!(row["kind"].as_str(), Some("skill" | "command")) {
        return None;
    }
    let mut item = fields(row, &["id", "name", "insert", "kind"]);
    for key in ["note", "args"] {
        if let Ok(s) = string(row, key, 4096) {
            item[key] = s.into();
        }
    }
    if let Some(terminal) = row.get("terminal") {
        item["terminal"] = terminal.as_bool().unwrap_or(true).into();
    }
    if let Some(action) = row.get("opens") {
        // Older pages only know terminal. A redirect is never a draft, even
        // if the server omitted that flag or a future action is unknown.
        item["terminal"] = true.into();
        if matches!(action.as_str(), Some("model" | "effort" | "mode" | "new")) {
            item["opens"] = action.clone();
        }
    } else if matches!(insert, "/new" | "/clear") && row["kind"] == "command" {
        // This is a listed entry, not a new command synthesized by the host.
        item["opens"] = json!("new");
        item["terminal"] = true.into();
    } else if row.get("confirm").is_some() {
        match string(row, "confirm", 1024) {
            Ok(message) if !message.trim().is_empty() => item["confirm"] = message.into(),
            _ => item["terminal"] = true.into(),
        }
    }
    Some(item)
}

pub(super) fn allows(list: &Value, command: &str, text: &str) -> bool {
    let Some(items) = list["items"].as_array() else {
        return false;
    };
    let mut matches = items.iter().filter(|c| c["id"] == command);
    let Some(item) = matches.next().and_then(project) else {
        return false;
    };
    if matches.next().is_some() || item["terminal"] == true || item.get("opens").is_some() {
        return false;
    }
    item["insert"].as_str().is_some_and(|insert| {
        let key = insert.trim_end();
        (key.starts_with('/') || (item["kind"] == "skill" && key.starts_with('$') && key.len() > 1))
            && (text == key
                || text
                    .strip_prefix(key)
                    .is_some_and(|tail| tail.starts_with(' ')))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(cmd: &str) -> Value {
        json!({"id":"c","name":cmd,"kind":"command","insert":cmd,"private":"discard"})
    }

    #[test]
    fn redirects_never_send_even_if_terminal_is_missing() {
        for (cmd, action) in [
            ("/clear", "new"),
            ("/new", "new"),
            ("/model", "model"),
            ("/effort", "effort"),
            ("/mode", "mode"),
            ("/future", "future"),
        ] {
            let mut row = entry(cmd);
            row["opens"] = action.into();
            let item = project(&row).unwrap();
            assert_eq!(item["terminal"], true);
            assert!(item.get("private").is_none());
            if action == "future" {
                assert!(item.get("opens").is_none());
            } else {
                assert_eq!(item["opens"], action);
            }
            let list = json!({"items":[row]});
            assert!(!allows(&list, "c", cmd));
            assert!(!allows(&list, "c", &format!("{cmd} extra")));
        }
        for cmd in ["/new", "/clear"] {
            let row = entry(cmd);
            assert_eq!(project(&row).unwrap()["opens"], "new");
            assert!(!allows(&json!({"items":[row]}), "c", cmd));
        }
    }

    #[test]
    fn only_codex_skill_entries_may_use_a_dollar_insert() {
        let mut item = entry("/skill:demo");
        item["insert"] = "$demo".into();
        assert!(!allows(&json!({"items":[item]}), "c", "$demo"));
        item["kind"] = "skill".into();
        let list = json!({"items":[item]});
        assert!(allows(&list, "c", "$demo search"));
        assert!(!allows(&list, "c", "$demo2"));
        assert!(!allows(&list, "c", "/skill:demo"));
    }
    #[test]
    fn confirmation_is_plain_display_text_not_authority() {
        let mut row = entry("/compact");
        row["confirm"] = json!("压缩当前上下文？");
        assert_eq!(project(&row).unwrap()["confirm"], row["confirm"]);
        let list = json!({"items":[row]});
        assert!(allows(&list, "c", "/compact keep details"));
        assert!(!allows(&list, "c", "/compactx"));
        assert!(!allows(&json!({"items":[row,row]}), "c", "/compact"));
        for bad in [json!(false), Value::Null, json!(" ")] {
            row["confirm"] = bad;
            assert!(!allows(&json!({"items":[row]}), "c", "/compact"));
        }
        row["opens"] = Value::Null;
        assert_eq!(project(&row).unwrap()["terminal"], true);
    }
}
