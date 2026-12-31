use super::{
    timeline::{text, Timeline},
    Record, Result, STALE,
};
use crate::history::providers::pi::ms;
use serde_json::{json, Value};
use std::path::Path;
#[cfg(test)]
pub(super) fn decode(data: &[u8], record: &Record) -> Result<Timeline> {
    let mut out = Timeline::default();
    append(&mut out, data, record, 0)?;
    Ok(out)
}
#[cfg(test)]
fn append(out: &mut Timeline, data: &[u8], record: &Record, base: usize) -> Result<()> {
    apply(
        out,
        super::timeline::records(data).map(|v| v.map(|(n, r)| (base + n, r))),
        record,
        base > 0,
    )
}
pub(super) fn projected(data: &[u8]) -> impl Iterator<Item = Result<(usize, Value)>> + '_ {
    data.split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).map_err(|_| STALE))
}
pub(super) fn apply(
    out: &mut Timeline,
    rows: impl Iterator<Item = Result<(usize, Value)>>,
    record: &Record,
    mut verified: bool,
) -> Result<()> {
    for item in rows {
        let (offset, row) = item?;
        if row["isSidechain"] == true || !row["agentId"].is_null() {
            continue;
        }
        if row["type"] == "ai-title" && row["sessionId"] == record.identity.id {
            out.title = row["aiTitle"]
                .as_str()
                .and_then(crate::history::title::name);
        }
        if row["type"] == "attachment" && row["sessionId"] == record.identity.id {
            if let Some(path) = row["filename"].as_str() {
                out.book.at(&row, offset);
                out.resolve_staged(path, &row, false);
            }
            continue;
        }
        let user = row["type"] == "user";
        if !user && row["type"] != "assistant" {
            continue;
        }
        if row["sessionId"] != record.identity.id {
            return Err(STALE);
        }
        if !verified {
            if row["cwd"].as_str().map(Path::new) != Some(record.cwd.as_path()) {
                return Err(STALE);
            }
            verified = true;
        }
        // Claude records local slash commands and their stdout as user
        // rows. Use provenance; pasted XML and real prompts remain intact.
        if user && row["rowSource"] == "local" {
            continue;
        }
        let id = row["uuid"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("offset:{offset}"));
        if !out.uuids.insert(id.clone()) {
            continue;
        }
        if !user
            && row["isMeta"] != true
            && row["isApiErrorMessage"] != true
            && row["message"]["stop_reason"] != "error"
        {
            // Last root assistant only. An unknown model on a newer reply
            // clears old evidence instead of resurrecting a previous choice.
            out.cc101_model = row["message"]["model"]
                .as_str()
                .filter(|id| {
                    id.len() <= 96
                        && id.starts_with("claude-")
                        && id
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                })
                .map(str::to_owned);
        }
        out.usage.claude(&row);
        out.tasks.claude(&row, ms(&row["timestamp"]));
        // Timeline rows can merge several assistant entries. Pin the exact
        // last native answer, not the first row of the merged response.
        out.answer = (!user)
            .then(|| row["uuid"].as_str())
            .flatten()
            .map(|uuid| super::digest(&[uuid.as_bytes()]));
        let content = &row["message"]["content"];
        if !user {
            if row["isApiErrorMessage"] == true || row["message"]["stop_reason"] == "error" {
                if row["willRetry"] != true && row["retrying"] != true {
                    let message = text(content);
                    out.failure(
                        &id,
                        ms(&row["timestamp"]),
                        if message.is_empty() {
                            row["error"].as_str().unwrap_or_default()
                        } else {
                            &message
                        },
                    );
                }
                continue;
            }
            out.retry_succeeded();
        }
        if user && interruption(&row) {
            out.interrupted(&id, ms(&row["timestamp"]));
            continue;
        }
        let meta = row["isMeta"] == true;
        out.begin(&id, user, ms(&row["timestamp"]));
        if !meta {
            if let Some(s) = content.as_str() {
                if user {
                    project_user(out, s)
                } else {
                    out.prose(s, false)
                }
            }
        }
        out.book.at(&row, offset);
        for (index, part) in content.as_array().into_iter().flatten().enumerate() {
            out.book.part = index;
            match part["type"].as_str() {
                Some("tool_result") => {
                    let diff = row["toolUseResult"]["structuredPatch"]
                        .as_array()
                        .map(|hunks| {
                            hunks
                                .iter()
                                .flat_map(|h| h["lines"].as_array().into_iter().flatten())
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join("\n")
                        });
                    let call = part["tool_use_id"].as_str().unwrap_or_default();
                    out.tool_metadata(call, part);
                    out.result(
                        call,
                        &text(&part["content"]),
                        part["is_error"] == true,
                        diff.as_deref(),
                    );
                }
                _ if meta => (),
                Some("text") if user => {
                    project_user(out, part["text"].as_str().unwrap_or_default())
                }
                Some("text") => out.prose(part["text"].as_str().unwrap_or_default(), false),
                Some("tool_use") if !user => out.call(
                    part["id"].as_str().unwrap_or_default(),
                    part["name"].as_str().unwrap_or_default(),
                    &part["input"],
                ),
                Some("image") => out.image_part(part, index),
                Some("thinking" | "redacted_thinking") => (),
                _ => out.block(json!({"type":"unknown"})),
            }
        }
        out.finish()
    }
    if !verified {
        return Err(STALE);
    }
    Ok(())
}

/// Claude Code stores its own stop marker as a user row. Typed prompts are
/// `recorded` (or carry no source), so the same words from a person stay a
/// message. A row without provenance is never guessed from its text.
fn interruption(row: &Value) -> bool {
    row["rowSource"] == "harness"
        && row["isMeta"] != true
        && row["message"]["content"].as_array().is_some_and(|parts| {
            parts.len() == 1
                && parts[0]["type"] == "text"
                && matches!(
                    parts[0]["text"].as_str(),
                    Some(
                        "[Request interrupted by user]"
                            | "[Request interrupted by user for tool use]"
                    )
                )
        })
}

fn project_user(out: &mut Timeline, mut s: &str) {
    while let Some(rest) = s.strip_prefix("@/ccbt/clipboard/muyun-") {
        let (line, tail) = rest.split_once('\n').unwrap_or((rest, ""));
        let Some((token, ext)) = line.split_once('.') else {
            break;
        };
        if token.len() != 32
            || !token.bytes().all(|b| b.is_ascii_hexdigit())
            || !matches!(ext, "png" | "jpg" | "webp")
        {
            break;
        }
        out.staged_image(&format!("/ccbt/clipboard/muyun-{line}"));
        s = tail;
    }
    out.prose(s, true)
}

#[test]
fn only_owned_bridge_lines_are_displayed_as_attachments() {
    let mut out = Timeline::default();
    out.begin("test", true, None);
    let keep = "@/ccbt/clipboard/image.png\nbody";
    project_user(
        &mut out,
        &format!("@/ccbt/clipboard/muyun-{}.png\n{keep}", "a".repeat(32)),
    );
    assert_eq!(out.rows[0]["blocks"][0]["type"], "image");
    assert_eq!(out.rows[0]["blocks"][1]["text"], keep);
}

#[cfg(test)]
fn fixture() -> Record {
    Record {
        identity: super::Identity {
            id: "fake".into(),
            account: "test".into(),
            locator: "fake".into(),
        },
        cwd: "/fixture".into(),
        fingerprint: 0,
        title: String::new(),
        title_pending: false,
        updated_ms: 0,
    }
}

#[test]
fn only_harness_stop_markers_become_interruptions() {
    let rec = fixture();
    let plain = "[Request interrupted by user]";
    let tool = "[Request interrupted by user for tool use]";
    let row = |uuid: &str, source: Value, content: Value| {
        let mut row = json!({"type":"user","uuid":uuid,"sessionId":"fake","cwd":"/fixture","message":{"content":content}});
        if !source.is_null() {
            row["rowSource"] = source;
        }
        format!("{row}\n")
    };
    let part = |s: &str| json!([{"type":"text","text":s}]);
    let reply = |uuid: &str| {
        format!(
            "{}\n",
            json!({"type":"assistant","uuid":uuid,"sessionId":"fake","message":{"content":"reply"}})
        )
    };
    let shape = |out: &Timeline| {
        out.rows
            .iter()
            .map(|r| format!("{}:{}", r["role"], r["blocks"][0]["type"]).replace('"', ""))
            .collect::<Vec<_>>()
    };
    let system = "system:interrupted";
    // Reading history.
    let old = [
        row("1", "recorded".into(), json!("go")),
        reply("2"),
        row("3", "harness".into(), part(tool)),
        row("4", "harness".into(), part(plain)),
    ]
    .concat();
    let mut out = decode(old.as_bytes(), &rec).unwrap();
    assert_eq!(
        shape(&out),
        ["user:plain", "assistant:text", system, system]
    );
    assert!(!out.rows[2].to_string().contains("Request"));
    assert!(out.answer.is_none());
    // The same window while it is open. A later reply is a new message.
    let live = [reply("5"), row("6", "harness".into(), part(plain))].concat();
    append(&mut out, live.as_bytes(), &rec, 4096).unwrap();
    assert_eq!(shape(&out)[4..], ["assistant:text", system]);
    append(&mut out, live.as_bytes(), &rec, 8192).unwrap();
    assert_eq!(out.rows.len(), 6);
    // Typed, quoted, combined or unattributed text is never rewritten.
    let typed = [
        row("a", "recorded".into(), json!(plain)),
        row("b", "recorded".into(), part(tool)),
        row("c", Value::Null, part(plain)),
        row("d", "harness".into(), part(&format!("why {plain}?"))),
        row(
            "e",
            "harness".into(),
            json!([{"type":"text","text":plain},{"type":"text","text":"more"}]),
        ),
    ]
    .concat();
    let out = decode(typed.as_bytes(), &rec).unwrap();
    assert_eq!(shape(&out), ["user:plain"; 5]);
    assert_eq!(out.rows[0]["blocks"][0]["text"], plain);
}

#[test]
fn claude_record_boundaries() {
    let rec = fixture();
    let raw = concat!(
        r#"{"type":"user","uuid":"a","cwd":"/fixture","sessionId":"fake","message":{"content":"hello"}}"#,
        "\n",
        r#"{"type":"user","uuid":"a","cwd":"/fixture","sessionId":"fake","message":{"content":"hello"}}"#,
        "\n",
        r#"{"type":"assistant","uuid":"b","sessionId":"fake","message":{"content":[{"type":"tool_use","id":"tool","name":"Edit","input":{"file_path":"x"}}]}}"#,
        "\n",
        r#"{"type":"user","uuid":"c","sessionId":"fake","message":{"content":[{"type":"tool_result","tool_use_id":"tool","content":"done"}]},"toolUseResult":{"structuredPatch":[{"lines":["-a","+b"]}]}}"#,
        "\n",
        r#"{"type":"user","isSidechain":true,"message":{"content":"hide"}}"#,
        "\n",
        "{"
    );
    let rows = decode(raw.as_bytes(), &rec).unwrap().rows;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["blocks"][0]["calls"][0]["state"], "done");
    assert_eq!(rows[1]["blocks"][1]["files"][0]["path"], "x");
    assert!(decode(raw.replace("fake", "wrong").as_bytes(), &rec).is_err());
    let command = "<command-name>/model</command-name>";
    let local = json!({"type":"user","rowSource":"local","sessionId":"fake","cwd":"/fixture","message":{"content":command}});
    let mut literal = local.clone();
    literal["rowSource"] = Value::Null;
    let mut out = decode(format!("{local}\n{literal}\n").as_bytes(), &rec).unwrap();
    assert_eq!(out.rows.len(), 1);
    assert_eq!(out.rows[0]["blocks"][0]["text"], command);
    append(&mut out, format!("{local}\n").as_bytes(), &rec, 1024).unwrap();
    assert_eq!(out.rows.len(), 1);
    let mut row = json!({"type":"assistant","uuid":"model1","sessionId":"fake","message":{"model":"claude-opus-5-6","content":"reply"}});
    append(&mut out, format!("{row}\n").as_bytes(), &rec, 2048).unwrap();
    row["uuid"] = "model2".into();
    row["isSidechain"] = true.into();
    row["message"]["model"] = "claude-sonnet-4-6".into();
    append(&mut out, format!("{row}\n").as_bytes(), &rec, 3072).unwrap();
    assert_eq!(out.cc101_model.as_deref(), Some("claude-opus-5-6"));
    row["isSidechain"] = false.into();
    append(&mut out, format!("{row}\n").as_bytes(), &rec, 4096).unwrap();
    assert_eq!(out.cc101_model.as_deref(), Some("claude-sonnet-4-6"));
    row["uuid"] = "model3".into();
    row["message"]["model"] = Value::Null;
    append(&mut out, format!("{row}\n").as_bytes(), &rec, 5120).unwrap();
    assert!(out.cc101_model.is_none());
}
