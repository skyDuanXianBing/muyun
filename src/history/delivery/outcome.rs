//! A prompt returning to idle is not evidence of a successful answer.
//! Read only a bounded native tail, on the delivery worker, never per frame.
use super::{Proof, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};

impl Proof {
    pub(crate) fn turn_result(&self) -> Result<[u8; 32]> {
        result(&self.native_tail()?, &self.evidence.provider, &self.key.id)
    }
    pub(super) fn native_tail(&self) -> Result<Vec<u8>> {
        let src = self.evidence.provider.as_str();
        let bytes = if matches!(src, "claude" | "cc101") {
            crate::history::providers::cc101::Stream::tail(
                &self.key,
                self.record_cwd.as_deref().ok_or("binding_stale")?,
            )
            .map_err(|_| "unavailable")?
        } else {
            let mut f =
                crate::history::reader::regular(&self.key.locator).map_err(|_| "unavailable")?;
            let len = f.metadata().map_err(|_| "unavailable")?.len();
            let start = len.saturating_sub(1024 * 1024);
            f.seek(SeekFrom::Start(start)).map_err(|_| "unavailable")?;
            let mut bytes = Vec::new();
            f.take(len - start)
                .read_to_end(&mut bytes)
                .map_err(|_| "unavailable")?;
            if start != 0 {
                let first = bytes
                    .iter()
                    .position(|&b| b == b'\n')
                    .ok_or("status_unknown")?;
                bytes.drain(..=first);
            }
            bytes
        };
        Ok(bytes)
    }
}
fn failed(error: &Value) -> &'static str {
    let raw = error.to_string().to_ascii_lowercase();
    if [
        "quota",
        "credit",
        "billing",
        "usage limit",
        "insufficient balance",
    ]
    .iter()
    .any(|k| raw.contains(k))
    {
        "quota"
    } else {
        "source_error"
    }
}

fn result(data: &[u8], src: &str, id: &str) -> Result<[u8; 32]> {
    if !data.ends_with(b"\n") {
        return Err("status_unknown");
    }
    for row in data.rsplit(|b| *b == b'\n').filter(|r| !r.is_empty()) {
        let v: Value = serde_json::from_slice(row).map_err(|_| "status_unknown")?;
        let m = &v["message"];
        match src {
            "pi" if v["type"] == "message" => {
                match (m["role"].as_str(), m["stopReason"].as_str()) {
                    (Some("assistant"), Some("stop")) if m["errorMessage"].is_null() => (),
                    (_, Some("aborted")) => return Err("stopped"),
                    (_, Some("error")) => return Err(failed(&m["errorMessage"])),
                    _ => return Err("status_unknown"),
                }
            }
            "codex" if v["type"] == "event_msg" => {
                let e = &v["payload"];
                match e["type"].as_str() {
                    Some("task_complete" | "turn_complete" | "turn_completed")
                        if e["error"].is_null()
                            && (e["status"].is_null() || e["status"] == "completed") => {}
                    Some("turn_aborted" | "task_aborted") => return Err("stopped"),
                    Some(
                        "task_complete" | "turn_complete" | "turn_completed" | "error"
                        | "turn_failed",
                    ) => return Err(failed(e)),
                    Some("user_message" | "task_started" | "turn_started" | "agent_message") => {
                        return Err("status_unknown")
                    }
                    _ => continue,
                }
            }
            "cc101" | "claude"
                if v["isSidechain"] != true
                    && v["agentId"].is_null()
                    && v["rowSource"] != "local" =>
            {
                if v["type"] == "system" && v["subtype"] == "api_error" {
                    return Err(failed(&v));
                }
                if v["type"] != "assistant" && v["type"] != "user" {
                    continue;
                }
                if v["sessionId"] != id {
                    return Err("binding_stale");
                }
                if v["isApiErrorMessage"] == true || m["stop_reason"] == "error" {
                    return Err(failed(&v));
                }
                if v["type"] != "assistant" || m["stop_reason"] != "end_turn" {
                    return Err("status_unknown");
                }
            }
            _ => continue,
        }
        return Ok(Sha256::digest(row).into());
    }
    Err("status_unknown")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn newest_turn_only_and_no_retry_after_failure() {
        let pi=b"{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"stopReason\":\"stop\"}}\n";
        assert!(result(pi, "pi", "").is_ok());
        for (reason, code) in [
            ("aborted", "stopped"),
            ("error", "source_error"),
            ("toolUse", "status_unknown"),
        ] {
            let mut rows = pi.to_vec();
            rows.extend(
                format!("{{\"type\":\"message\",\"message\":{{\"stopReason\":\"{reason}\"}}}}\n")
                    .bytes(),
            );
            assert_eq!(result(&rows, "pi", ""), Err(code));
        }
        assert_eq!(result(b"{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\",\"error\":{\"message\":\"quota\"}}}\n","codex",""),Err("quota"));
        assert_eq!(result(b"{\"type\":\"assistant\",\"sessionId\":\"x\",\"isApiErrorMessage\":true,\"message\":{\"stop_reason\":\"end_turn\"}}\n","cc101","x"),Err("source_error"));
        assert!(result(&pi[..pi.len() - 1], "pi", "").is_err());
    }
}
