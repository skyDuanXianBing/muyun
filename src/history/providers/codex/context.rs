//! Codex also writes model context as response_item/message/role=user.
//! This is not the authoritative user event. A typed or pasted copy in
//! UserMessage/user_message must remain visible and usable as a receipt.
use serde_json::Value;

fn wrapped(s: &str, open: &str, close: &str) -> bool {
    s.strip_prefix(open)
        .and_then(|body| body.strip_suffix(close))
        .is_some_and(|body| !body.contains(close) && !body.contains(open))
}

fn context_block(text: &str) -> bool {
    let s = text.trim();
    if s.starts_with("# AGENTS.md instructions") {
        return s.contains("\n<INSTRUCTIONS>") && s.ends_with("</INSTRUCTIONS>");
    }
    if wrapped(s, "<environment_context>", "</environment_context>") {
        return s.contains("<workspace_roots>")
            && s.contains("</workspace_roots>")
            && (s.contains("<permission_profile>") || s.contains("<permission_profile "));
    }
    wrapped(s, "<turn_aborted>", "</turn_aborted>")
        || (wrapped(s, "<skill>", "</skill>") && s.contains("<name>") && s.contains("<path>"))
        || (wrapped(s, "<external_automation_run>", "</external_automation_run>")
            && s.contains("<automation_id>")
            && s.contains("<instructions>"))
}

pub(in crate::history) fn injected(row: &Value, item: &Value) -> bool {
    if row["type"] != "response_item" || item["type"] != "message" || item["role"] != "user" {
        return false;
    }
    for source in [&item["source"], &item["origin"], &row["source"]] {
        match source.as_str() {
            Some("user" | "human" | "user_input") => return false,
            Some("system" | "environment" | "developer" | "injected") => return true,
            _ => (),
        }
    }
    match &item["content"] {
        Value::String(s) => context_block(s),
        Value::Array(parts) if !parts.is_empty() => parts.iter().all(|part| {
            matches!(part["type"].as_str(), Some("input_text" | "text"))
                && part["text"].as_str().is_some_and(context_block)
        }),
        _ => false,
    }
}

// DB titles are bounded metadata, not transcript evidence. Do not read
// rollouts during list/search or interpret a user-assigned name as XML.
pub(super) fn fallback_title(s: &str) -> String {
    let paired = s.split_once("</INSTRUCTIONS>").is_some_and(|(head, tail)| {
        head.trim_start().starts_with("# AGENTS.md instructions")
            && head.contains("\n<INSTRUCTIONS>")
            && context_block(tail)
    });
    if context_block(s) || paired {
        return String::new();
    }
    super::title::first_sentence(s)
}

#[test]
fn title_skips_known_context_not_mentions() {
    let env="<environment_context><workspace_roots></workspace_roots><permission_profile name=\"test\"/></environment_context>";
    assert!(fallback_title(env).is_empty());
    assert!(fallback_title(&format!(
        "# AGENTS.md instructions\n<INSTRUCTIONS>fixture</INSTRUCTIONS>\n{env}"
    ))
    .is_empty());
    assert!(fallback_title(&format!("Discuss this: {env}")).starts_with("Discuss this:"));
}
