//! Provider terminal failures only. Never infer billing or auth errors
//! from conversation text or normal tool results. Only publish recognized
//! source fragments, not headers, JSON envelopes, request IDs or URLs.
use super::timeline::Timeline;
use serde_json::{json, Value};

pub(super) struct Failure {
    key: String,
    ts: Option<i64>,
    block: Value,
}

// Higher-specificity phrases win over an outer HTTP status (for example,
// a quota exhaustion reported through a generic rate-limit envelope).
const KINDS: &[(&str, &[&str])] = &[
    (
        "credits",
        &[
            "insufficient balance",
            "insufficient_balance",
            "credit balance is too low",
            "out of credits",
            "insufficient credits",
            "payment required",
            "余额不足",
            "402",
        ],
    ),
    (
        "quota",
        &[
            "insufficient_quota",
            "quota exceeded",
            "exceeded your current quota",
            "usage limit",
            "quota exhausted",
            "额度用完",
            "quota_error",
        ],
    ),
    (
        "auth",
        &[
            "invalid api key",
            "incorrect api key",
            "invalid_api_key",
            "authentication_error",
            "unauthorized",
            "not logged in",
            "authentication failed",
            "token expired",
            "login required",
            "401",
        ],
    ),
    (
        "denied",
        &[
            "permission denied",
            "permission_error",
            "forbidden",
            "access denied",
            "not authorized",
            "403",
        ],
    ),
    (
        "context",
        &[
            "context_length_exceeded",
            "context window",
            "maximum context length",
            "prompt is too long",
            "context limit",
            "context overflow",
            "too many input tokens",
        ],
    ),
    (
        "model",
        &[
            "model_not_found",
            "model not found",
            "unsupported model",
            "model is not supported",
            "model is not available",
            "model unavailable",
        ],
    ),
    (
        "rate_limit",
        &["rate limit", "rate_limit", "too many requests", "429"],
    ),
    (
        "timeout",
        &["timed out", "timeout", "etimedout", "408", "504"],
    ),
    (
        "overloaded",
        &[
            "overloaded",
            "server busy",
            "service unavailable",
            "temporarily unavailable",
            "529",
            "503",
        ],
    ),
    (
        "network",
        &[
            "connection error",
            "connection refused",
            "connection reset",
            "connection failed",
            "network error",
            "socket hang up",
            "failed to fetch",
            "fetch failed",
            "econnreset",
            "econnrefused",
            "enotfound",
            "stream disconnected",
            "dns error",
        ],
    ),
];

fn safe_block(raw: &str) -> Value {
    let raw = &raw[..raw.floor_char_boundary(raw.len().min(16384))];
    let lower = raw.to_ascii_lowercase();
    let mut block = json!({"type":"error"});
    for (kind, phrases) in KINDS {
        for phrase in *phrases {
            let numeric = phrase.bytes().all(|b| b.is_ascii_digit());
            let Some((start, _)) = lower.match_indices(phrase).find(|(i, _)| {
                let before = &lower[..*i];
                let after = &lower[*i + phrase.len()..];
                if numeric
                    && !before.trim().is_empty()
                    && !["http ", "status ", "api error: ", "status code: "]
                        .iter()
                        .any(|s| before.ends_with(s))
                {
                    return false;
                }
                !before.ends_with(|c: char| c.is_ascii_alphanumeric())
                    && !after.starts_with(|c: char| c.is_ascii_alphanumeric())
            }) else {
                continue;
            };
            let mut start_detail = start;
            if !numeric && start >= 4 {
                let prefix = &raw.as_bytes()[start - 4..start];
                if prefix[0].is_ascii_digit()
                    && prefix[1].is_ascii_digit()
                    && prefix[2].is_ascii_digit()
                    && prefix[3] == b' '
                    && start == 4
                {
                    start_detail = 0
                }
            }
            block["kind"] = json!(kind);
            block["detail"] = json!(&raw[start_detail..start + phrase.len()]);
            return block;
        }
    }
    block
}

impl Timeline {
    pub(super) fn failure(&mut self, key: &str, ts: Option<i64>, raw: &str) {
        self.pending_failure = Some(Failure {
            key: key.to_owned(),
            ts,
            block: safe_block(raw),
        });
    }
    pub(super) fn settle(&mut self, session: &Value) {
        if session["live"] == true && !matches!(session["state"].as_str(), Some("done" | "idle")) {
            return;
        }
        self.flush_failure();
    }
    pub(super) fn flush_failure(&mut self) {
        if let Some(fail) = self.pending_failure.take() {
            self.begin(&fail.key, false, fail.ts);
            self.block(fail.block);
            self.finish();
            self.split();
        }
    }
    pub(super) fn retry_succeeded(&mut self) {
        self.pending_failure = None
    }
}

pub(super) fn codex(out: &mut Timeline, key: &str, ts: Option<i64>, item: &Value) -> bool {
    let kind = item["type"].as_str();
    if kind == Some("stream_error") {
        return true;
    }
    let completed = matches!(
        kind,
        Some("task_complete" | "turn_complete" | "turn_completed")
    );
    let failed = matches!(kind, Some("error" | "turn_failed"))
        || (completed
            && (item["status"] == "failed"
                || item["error"].is_object()
                || item["error"].is_string()));
    if !failed {
        return false;
    }
    if item["will_retry"] == true || item["willRetry"] == true || item["retrying"] == true {
        return true;
    }
    let raw = item["message"]
        .as_str()
        .or_else(|| item["error"]["message"].as_str())
        .or_else(|| item["error"].as_str())
        .unwrap_or_default();
    out.failure(key, ts, raw);
    if completed {
        out.flush_failure()
    }
    true
}
#[cfg(test)]
mod tests;
