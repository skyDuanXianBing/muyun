//! Last measured context, not total billed tokens. No counting text or
//! inferring a context limit from a model name or a rounded footer.
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Default, PartialEq)]
pub(super) struct Usage {
    context: Option<(u64, Option<u64>)>,
    windows: Vec<Value>,
}

fn count(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| *n <= 9_007_199_254_740_991)
}
fn measured(used: Option<u64>, window: &Value) -> Option<(u64, Option<u64>)> {
    let used = used.filter(|v| *v > 0 && *v <= 9_007_199_254_740_991)?;
    Some((used, count(window).filter(|n| *n >= used)))
}
fn window(key: &str, v: &Value) -> Option<Value> {
    let minutes = v["window_minutes"]
        .as_u64()
        .filter(|m| (1..=525600).contains(m))?;
    let label = match minutes {
        300 => "5 小时额度".to_owned(),
        10080 => "7 天额度".to_owned(),
        _ => format!("{minutes} 分钟额度"),
    };
    let pct = v["used_percent"]
        .as_f64()
        .filter(|n| (0.0..=100.0).contains(n))?;
    let mut q = json!({"id":key,"label":label,"percent":pct});
    if !v["resets_at"].is_null() {
        let seconds = v["resets_at"]
            .as_u64()
            .filter(|n| (1..=253_402_300_799).contains(n))?;
        q["resetsAt"] = json!(seconds * 1000);
    }
    Some(q)
}
impl Usage {
    pub(super) fn pi(&mut self, row: &Value) {
        match row["type"].as_str() {
            Some("compaction" | "branch_summary" | "model_change" | "context_edit") => {
                self.context = None
            }
            Some("message") => {
                let m = &row["message"];
                self.context = if m["role"] == "assistant"
                    && !matches!(m["stopReason"].as_str(), Some("error" | "aborted"))
                {
                    let u = &m["usage"];
                    // Pi calculateContextTokens uses totalTokens, or the
                    // four non-overlapping components. Reasoning is included.
                    let used = count(&u["totalTokens"]).filter(|v| *v != 0).or_else(|| {
                        ["input", "output", "cacheRead", "cacheWrite"]
                            .iter()
                            .try_fold(0u64, |n, k| n.checked_add(count(&u[*k])?))
                    });
                    measured(used, &m["contextWindow"])
                } else {
                    None
                };
            }
            _ => (),
        }
    }
    pub(super) fn claude(&mut self, row: &Value) {
        let m = &row["message"];
        // Claude's status line defines the measured context as the input
        // plus both cache components. Output is not an input component.
        self.context = if row["type"] == "assistant"
            && row["isApiErrorMessage"] != true
            && m["stop_reason"] != "error"
        {
            let used = [
                "input_tokens",
                "cache_creation_input_tokens",
                "cache_read_input_tokens",
            ]
            .iter()
            .try_fold(0u64, |n, k| n.checked_add(count(&m["usage"][*k])?));
            measured(used, &m["context_window_size"])
        } else {
            None
        };
    }
    pub(super) fn codex(&mut self, row: &Value) {
        let p = &row["payload"];
        if row["type"] == "compacted" {
            self.context = None;
        }
        if row["type"] != "event_msg" {
            return;
        }
        match p["type"].as_str() {
            Some(
                "task_started" | "turn_started" | "turn_aborted" | "context_compacted"
                | "user_message" | "error",
            ) => self.context = None,
            Some("token_count") => {
                if let Some(info) = p["info"].as_object() {
                    let last = info.get("last_token_usage");
                    if let Some(last) = last {
                        self.context = measured(
                            count(&last["total_tokens"]),
                            &p["info"]["model_context_window"],
                        );
                    }
                }
                let limits = &p["rate_limits"];
                if limits.is_object()
                    && (limits["limit_id"].is_null() || limits["limit_id"] == "codex")
                {
                    self.windows = ["primary", "secondary"]
                        .into_iter()
                        .filter_map(|key| window(key, &limits[key]))
                        .collect();
                }
            }
            _ => (),
        }
    }
    pub(super) fn expire(&mut self) {
        if self.windows.is_empty() {
            return;
        }
        let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            self.windows.clear();
            return;
        };
        self.windows.retain(|q| {
            q["resetsAt"]
                .as_u64()
                .is_none_or(|ms| u128::from(ms) > now.as_millis())
        });
    }
    pub(super) fn controls(&self) -> Value {
        let mut controls = json!({"can":{}});
        if let Some((used, total)) = self.context {
            controls["usage"] = json!({"used":used});
            if let Some(total) = total {
                controls["usage"]["total"] = total.into();
            }
        }
        if !self.windows.is_empty() {
            controls["quota"] = json!(self.windows);
        }
        controls
    }
}

#[test]
fn exact_counts_only_no_cumulative_or_overlapping_fields() {
    let mut u = Usage::default();
    u.pi(&json!({"type":"message","message":{"role":"assistant","usage":{"input":5,"output":7,"cacheRead":9,"cacheWrite":3,"reasoning":5}}}));
    assert_eq!(u.controls()["usage"], json!({"used":24}));
    u.pi(&json!({"type":"compaction","tokensBefore":4000}));
    assert!(u.controls().get("usage").is_none());
    u.claude(&json!({"type":"assistant","message":{"usage":{"input_tokens":1,"cache_creation_input_tokens":2,"cache_read_input_tokens":3,"output_tokens":4}}}));
    assert_eq!(u.controls()["usage"], json!({"used":6}));
    u.claude(&json!({"type":"assistant","message":{"usage":{"input_tokens":23}}}));
    assert!(u.controls().get("usage").is_none());
    u.codex(&json!({"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"total_tokens":41},"total_token_usage":{"total_tokens":9001},"model_context_window":120},
            "rate_limits":{"limit_id":"codex","primary":{"used_percent":13.5,"window_minutes":300,"resets_at":4102444800u64},"secondary":{"used_percent":66,"window_minutes":10080,"resets_at":1},"credits":{"balance":"secret"}}}}));
    u.expire();
    let controls = u.controls();
    assert_eq!(controls["usage"], json!({"used":41,"total":120}));
    assert_eq!(
        controls["quota"],
        json!([{"id":"primary","label":"5 小时额度","percent":13.5,"resetsAt":4102444800000u64}])
    );
    u.codex(&json!({"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":102,"window_minutes":300}}}}));
    assert!(u.controls().get("quota").is_none());
    assert_eq!(u.controls()["usage"]["used"], 41);
    u.codex(&json!({"type":"event_msg","payload":{"type":"task_started"}}));
    assert!(u.controls().get("usage").is_none());
}
