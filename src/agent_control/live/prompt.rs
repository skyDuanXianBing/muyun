//! A prompt ID is a one-use receipt for a particular live dialog, not a
//! selector supplied by a caller. Only one native action may consume it.
mod parse;
#[cfg(test)]
mod tests;
use super::{Action, Live, Result};
use crate::api::schema::{ResponseResult, TranscriptAnswerParams, TranscriptPrompt};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

const CHANGED: &str = "prompt_changed";
struct Card {
    view: Value,
    keys: Vec<&'static str>,
    selected: usize,
}
impl Card {
    fn key(&self, p: &TranscriptAnswerParams) -> Result<&'static str> {
        if p.cancel {
            if p.text.is_some()
                || !p.option_ids.is_empty()
                || p.confirm
                || self.view["cancellable"] != true
            {
                return Err("denied");
            }
            return Ok("escape");
        }
        let [id] = p.option_ids.as_slice() else {
            return Err("denied");
        };
        let pos = self.view["options"]
            .as_array()
            .and_then(|opts| opts.iter().position(|v| v["id"] == *id))
            .ok_or(CHANGED)?;
        let option = &self.view["options"][pos];
        if (option["role"] == "allow" || option["risky"] == true)
            && self.view["body"]["truncated"] == true
        {
            return Err("needs_full_body");
        }
        if option["risky"] == true && !p.confirm {
            return Err("needs_confirm");
        }
        if p.text.is_some() {
            return Err("unsupported");
        }
        let key = *self.keys.get(pos).ok_or(CHANGED)?;
        if key == "enter" && self.selected != pos {
            return Err(CHANGED);
        }
        Ok(key)
    }
    fn digest(&self, live: &Live, epoch: u64) -> [u8; 32] {
        let b = &live.binding;
        let evidence = json!([
            b.workspace_id,
            b.session_id,
            b.pane_id,
            b.terminal_id,
            live.source,
            live.proof.foreground,
            live.proof.revision,
            epoch,
            self.selected,
            self.view
        ]);
        Sha256::digest(evidence.to_string().as_bytes()).into()
    }
}
struct Ticket {
    id: String,
    digest: [u8; 32],
    used: bool,
}
#[derive(Default)]
pub(crate) struct Book(HashMap<String, Ticket>);
impl Book {
    fn issue(&mut self, binding: &str, digest: [u8; 32]) -> Option<String> {
        if let Some(t) = self.0.get(binding).filter(|t| t.digest == digest) {
            return Some(t.id.clone());
        }
        if self.0.len() >= 256 && !self.0.contains_key(binding) {
            return None;
        }
        let id = crate::platform::new_start_token().ok()?;
        self.0.insert(
            binding.into(),
            Ticket {
                id: id.clone(),
                digest,
                used: false,
            },
        );
        Some(id)
    }
    fn take(&mut self, binding: &str, digest: [u8; 32], id: &str) -> Result<()> {
        let t = self
            .0
            .get_mut(binding)
            .filter(|t| !t.used && t.id == id && t.digest == digest)
            .ok_or(CHANGED)?;
        t.used = true;
        Ok(())
    }
    pub(crate) fn project(
        &mut self,
        live: &Live,
        screen: &str,
        epoch: Option<u64>,
        response: &mut ResponseResult,
    ) {
        let ResponseResult::TranscriptControls {
            controls,
            prompt,
            prompt_id,
            ..
        } = response
        else {
            return;
        };
        let terminal = &live.binding.terminal_id;
        let Some(epoch) = epoch else {
            self.0.remove(terminal);
            return;
        };
        let Some(mut card) = parse::parse(&live.source, screen, live.command.as_deref()) else {
            self.0.remove(terminal);
            return;
        };
        if let Some(id) = self.issue(terminal, card.digest(live, epoch)) {
            controls["can"]["answer"] = true.into();
            card.view["id"] = id.clone().into();
            *prompt_id = Some(id);
            *prompt = Some(TranscriptPrompt(card.view));
        }
    }
    pub(crate) fn answer(
        &mut self,
        live: &Live,
        p: &TranscriptAnswerParams,
        screen: &str,
        epoch: Option<u64>,
    ) -> Result<Action> {
        let card = parse::parse(&live.source, screen, live.command.as_deref());
        if live.started {
            // A redraw, a highlight change, or a changed title alone is not
            // proof that the CLI left its approval UI.
            return Ok(if epoch.is_none() && card.is_none() {
                Action::Done
            } else {
                Action::Wait
            });
        }
        let card = card.ok_or(CHANGED)?;
        let digest = card.digest(live, epoch.ok_or(CHANGED)?);
        let terminal = &live.binding.terminal_id;
        if !self
            .0
            .get(terminal)
            .is_some_and(|t| !t.used && t.id == p.prompt_id && t.digest == digest)
        {
            return Err(CHANGED);
        }
        let key = card.key(p)?;
        self.take(terminal, digest, &p.prompt_id)?;
        Ok(Action::Key(key))
    }
}
