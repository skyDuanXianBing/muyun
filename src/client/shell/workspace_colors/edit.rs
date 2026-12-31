//! Private companion to desktop-tags. No paths, endpoint selection or arbitrary
//! preference patches. Check the displayed tag snapshot inside the writer lock.
use super::{desktop_tags, WorkspaceColorTag as Tag, MAX_NAME_CHARS};
use crate::client::shell::preferences::{self, ClientChromePreferences};
use serde_json::{json, Value};
use std::io::{self, Read};

pub(crate) fn edit_desktop_tags() -> io::Result<()> {
    let path =
        preferences::path_for_local_endpoint(&crate::server::socket_paths::client_socket_path());
    let input: Value = serde_json::from_reader(io::stdin().lock().take(2 * 1024 * 1024))?;
    let mut code = "unavailable";
    let result = preferences::update(&path, |disk| {
        edit(disk, &input).map_err(|why| {
            code = why;
            why.to_string()
        })
    });
    let out = match result {
        Ok(disk) => desktop_tags(disk),
        Err(_) => json!({"code":code}),
    };
    serde_json::to_writer(io::stdout().lock(), &out).map_err(io::Error::other)
}

type Result<T> = std::result::Result<T, &'static str>;
fn tag(v: &Value) -> Result<Tag> {
    v.as_str().and_then(Tag::parse).ok_or("conflict")
}
fn set_name(disk: &mut ClientChromePreferences, t: Tag, name: &str) -> Result<()> {
    if name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err("name_invalid");
    }
    if let Some(name) = super::normalize_name(t, name) {
        disk.workspace_color_names.insert(t.key().into(), name);
    } else {
        disk.workspace_color_names.remove(t.key());
    }
    Ok(())
}
fn edit(disk: &mut ClientChromePreferences, input: &Value) -> Result<()> {
    if desktop_tags(disk.clone()) != input["expected"] {
        return Err("conflict");
    }
    let mut groups = super::order(&disk.color_group_order);
    // Include implicit groups from live workspace roots only. Stale IDs and
    // mixed-color linked children must not consume palette slots.
    for id in input["visible"].as_array().ok_or("conflict")? {
        let t = tag(id)?;
        if !groups.contains(&t) {
            groups.push(t)
        }
    }
    let p = &input["params"];
    let method = input["method"].as_str().ok_or("unsupported")?;
    let current = tag(&p["tagId"]);
    if method == "retain" {
        disk.color_group_order = groups.iter().map(|t| t.key().to_owned()).collect();
        return Ok(());
    }
    if method == "assign" {
        let ids = p["projectIds"]
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or("conflict")?;
        let target = if p.get("tagId") == Some(&Value::Null) {
            None
        } else {
            Some(current?)
        };
        if let Some(t) = target.filter(|t| !groups.contains(t)) {
            groups.push(t)
        }
        for id in ids {
            let id = id
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
                .ok_or("conflict")?;
            if let Some(t) = target {
                disk.workspace_colors.insert(id.into(), t.key().into());
            } else {
                disk.workspace_colors.remove(id);
            }
        }
    } else {
        let t = current?;
        if method != "tag.create" && !groups.contains(&t) {
            return Err("conflict");
        }
        match method {
            "tag.create" | "tag.rename" => {
                let name = p["name"].as_str().ok_or("name_invalid")?;
                if method == "tag.create" {
                    if groups.len() == Tag::ALL.len() {
                        return Err("tags_full");
                    }
                    if groups.contains(&t) {
                        return Err("conflict");
                    }
                    if name.trim().is_empty() {
                        return Err("name_invalid");
                    }
                    groups.push(t);
                    disk.collapsed_color_groups.retain(|v| v != t.key());
                }
                set_name(disk, t, name)?;
            }
            "tag.move" => {
                groups.retain(|&x| x != t);
                let index = match p.get("before") {
                    Some(Value::Null) => groups.len(),
                    Some(v) => {
                        let next = tag(v)?;
                        groups.iter().position(|&x| x == next).ok_or("conflict")?
                    }
                    None => return Err("conflict"),
                };
                groups.insert(index, t);
            }
            "tag.delete" => {
                if p["confirm"] != true {
                    return Err("needs_confirm");
                }
                groups.retain(|&x| x != t);
                disk.workspace_colors.retain(|_, v| v != t.key());
                disk.workspace_color_names.remove(t.key());
                disk.collapsed_color_groups.retain(|v| v != t.key());
            }
            "tag.recolor" => {
                let to = tag(&p["to"])?;
                if groups.contains(&to) {
                    return Err("conflict");
                }
                let name = disk
                    .workspace_color_names
                    .remove(t.key())
                    .unwrap_or_else(|| t.default_label().into());
                set_name(disk, to, &name)?;
                for value in disk.workspace_colors.values_mut().filter(|v| *v == t.key()) {
                    *value = to.key().into();
                }
                let collapsed = disk.collapsed_color_groups.iter().any(|v| v == t.key());
                disk.collapsed_color_groups
                    .retain(|v| v != t.key() && v != to.key());
                if collapsed {
                    disk.collapsed_color_groups.push(to.key().into());
                }
                *groups.iter_mut().find(|x| **x == t).ok_or("conflict")? = to;
            }
            _ => return Err("unsupported"),
        }
    }
    disk.color_group_order = groups.iter().map(|t| t.key().to_owned()).collect();
    Ok(())
}

#[test]
fn group_changes_are_conditional_and_do_not_touch_unrelated_settings() {
    let mut prefs:ClientChromePreferences=serde_json::from_value(json!({"workspace_colors":{"a":"blue"},"collapsed_color_groups":["blue"],"sidebar_collapsed":true})).unwrap();
    let apply = |disk: &mut ClientChromePreferences, method: &str, params: Value| {
        let input = json!({"method":method,"params":params,"expected":desktop_tags(disk.clone()),"visible":if disk.color_group_order.is_empty(){vec!["blue"]}else{vec![]}});
        edit(disk, &input)
    };
    let stale = json!({"method":"tag.delete","expected":desktop_tags(prefs.clone()),"visible":["blue"],"params":{"tagId":"blue","confirm":true}});
    apply(
        &mut prefs,
        "tag.create",
        json!({"tagId":"green","name":"空组"}),
    )
    .unwrap();
    assert_eq!(edit(&mut prefs, &stale), Err("conflict"));
    apply(
        &mut prefs,
        "tag.recolor",
        json!({"tagId":"blue","to":"red"}),
    )
    .unwrap();
    assert_eq!(prefs.workspace_colors["a"], "red");
    assert_eq!(prefs.workspace_color_names["red"], "Blue");
    assert_eq!(prefs.collapsed_color_groups, ["red"]);
    apply(
        &mut prefs,
        "tag.move",
        json!({"tagId":"green","before":"red"}),
    )
    .unwrap();
    assert_eq!(prefs.color_group_order, ["green", "red"]);
    assert_eq!(
        apply(&mut prefs, "tag.delete", json!({"tagId":"red"})),
        Err("needs_confirm")
    );
    apply(
        &mut prefs,
        "tag.delete",
        json!({"tagId":"red","confirm":true}),
    )
    .unwrap();
    assert!(prefs.workspace_colors.is_empty());
    assert_eq!(prefs.color_group_order, ["green"]);
    assert_eq!(prefs.sidebar_collapsed, Some(true));
}
