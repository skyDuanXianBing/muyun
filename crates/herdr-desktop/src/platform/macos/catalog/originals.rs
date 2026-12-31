//! One manager per Service. Private reader task IDs and encoded image bytes
//! never cross the WebKit bridge. Poll one bounded frame per pending request.
use super::super::{assets::Asset, files::operation_id, service::Delivery};
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
mod images;
#[cfg(test)]
mod tests;
const MAX: usize = 20 * 1024 * 1024;
struct Ticket {
    key: String,
    deadline: Instant,
    asset: Asset,
}
#[derive(Default)]
struct State {
    epoch: u64,
    tickets: VecDeque<Ticket>,
}
#[derive(Clone, Default)]
pub struct Vault(Arc<Mutex<State>>);
impl Vault {
    pub fn epoch(&self) -> u64 {
        self.0.lock().expect("image tickets").epoch
    }
    pub fn revoke(&self) {
        let mut state = self.0.lock().expect("image tickets");
        state.epoch = state.epoch.wrapping_add(1);
        state.tickets.clear();
    }
    fn issue(&self, epoch: u64, asset: Asset) -> Response {
        let mut state = self.0.lock().map_err(|_| error("unavailable"))?;
        if epoch != state.epoch {
            return Err(error("binding_stale"));
        }
        let key = operation_id();
        let result = json!({"url":format!("app-file://preview/{key}"),"size":asset.data.len(),"mime":asset.mime});
        let now = Instant::now();
        let q = &mut state.tickets;
        q.retain(|t| t.deadline > now);
        while q.len() >= 12
            || q.iter().map(|t| t.asset.data.len()).sum::<usize>() + asset.data.len() > 2 * MAX
        {
            q.pop_front();
        }
        q.push_back(Ticket {
            key,
            deadline: now + Duration::from_secs(30),
            asset,
        });
        Ok(result)
    }
    pub fn take(&self, key: &str) -> Option<(u64, Asset)> {
        let mut state = self.0.lock().ok()?;
        let i = state.tickets.iter().position(|t| t.key == key)?;
        let ticket = state.tickets.remove(i)?;
        (ticket.deadline > Instant::now()).then_some((state.epoch, ticket.asset))
    }
}
struct Pending {
    page: u64,
    id: u64,
    epoch: u64,
    binding: String,
    request: Value,
    image: bool,
    bytes: Vec<u8>,
    deadline: Instant,
}
#[derive(Default)]
pub struct Originals {
    pending: Vec<Pending>,
    pub vault: Vault,
    binding: Option<String>,
}
fn parameters(view: &View, job: &Job) -> Response {
    let p = &job.params;
    let image = job.method == "message.image";
    let key = if image { "imageRef" } else { "outputRef" };
    if !p.as_object().is_some_and(|m| {
        m.keys().all(|k| {
            matches!(
                k.as_str(),
                "sessionId" | "binding" | "messageId" | "blockId"
            ) || k == key
                || (!image && k == "cursor")
        })
    }) {
        return Err(error("denied"));
    }
    if p["sessionId"] != view.id || p["binding"] != view.public_binding {
        return Err(error("binding_stale"));
    }
    let mut args = json!({"sessionId":view.id,"binding":view.binding,"messageId":string(p,"messageId",256)?,"blockId":string(p,"blockId",512)?,"image":image,"ref":string(p,key,128)?});
    if p.get("cursor").is_some() {
        args["cursor"] = string(p, "cursor", 128)?.into();
    }
    Ok(args)
}
impl Originals {
    pub fn wait(&self, delay: Duration) -> Duration {
        if self.pending.is_empty() {
            delay
        } else {
            delay.min(Duration::from_millis(15))
        }
    }
    pub fn start(&mut self, c: &mut Catalog, job: &Job) -> Result<(), Value> {
        let view = c.view.as_ref().ok_or_else(|| error("binding_stale"))?;
        let params = parameters(view, job)?;
        let binding = view.public_binding.clone();
        let image = params["image"] == true;
        let epoch = self.vault.epoch();
        if self.pending.len() >= 3 || image && self.pending.iter().filter(|t| t.image).count() >= 2
        {
            return Err(error("busy"));
        }
        let task = c.call("transcript.original", params.clone())?;
        let request = json!({"sessionId":params["sessionId"],"binding":params["binding"],"task":string(&task,"task",128)?});
        self.pending.push(Pending {
            page: job.page,
            id: job.id,
            epoch,
            binding,
            request,
            image,
            bytes: vec![],
            deadline: Instant::now() + Duration::from_secs(15),
        });
        Ok(())
    }
    pub fn poll(&mut self, c: &mut Catalog) -> Vec<Delivery> {
        if let Ok(mut state) = self.vault.0.lock() {
            let now = Instant::now();
            state.tickets.retain(|t| t.deadline > now);
        }
        let current = c.view.as_ref().map(|v| &v.public_binding);
        if self.binding.as_ref() != current {
            self.vault.revoke();
            self.binding = current.cloned();
        }
        let mut replies = vec![];
        self.pending.retain_mut(|t| {
            let reply = match t.poll(c, &self.vault) {
                Ok(None) => return true,
                Ok(Some(v)) => Ok(v),
                Err(e) => Err(e),
            };
            replies.push(Delivery::Original(t.page, t.id, t.epoch, reply));
            false
        });
        replies
    }
}
impl Pending {
    fn valid(&self, c: &Catalog, vault: &Vault) -> bool {
        c.page == self.page
            && self.epoch == vault.epoch()
            && c.view
                .as_ref()
                .is_some_and(|v| v.public_binding == self.binding)
    }
    fn poll(&mut self, c: &mut Catalog, vault: &Vault) -> Result<Option<Value>, Value> {
        if !self.valid(c, vault) {
            return Err(error("binding_stale"));
        }
        if Instant::now() >= self.deadline {
            return Err(error("timeout"));
        }
        let frame = c.call("transcript.take", self.request.clone())?;
        if !self.valid(c, vault) {
            return Err(error("binding_stale"));
        }
        if frame["pending"] == true {
            return Ok(None);
        }
        if !self.image {
            let text = frame["text"]
                .as_str()
                .filter(|s| s.len() <= 64 * 1024)
                .ok_or_else(|| error("unavailable"))?;
            let n = frame["totalBytes"]
                .as_u64()
                .filter(|n| *n >= text.len() as u64)
                .ok_or_else(|| error("unavailable"))?;
            let mut result = json!({"text":text,"totalBytes":n});
            if let Some(next) = frame.get("next").and_then(Value::as_str) {
                result["next"] = next.into()
            }
            return Ok(Some(result));
        }
        let chunk = string(&frame, "data", 512 * 1024)?;
        STANDARD
            .decode_vec(chunk, &mut self.bytes)
            .map_err(|_| error("unsupported"))?;
        if self.bytes.len() > MAX {
            return Err(json!({"code":"too_large","size":self.bytes.len()}));
        }
        if frame["more"] == true {
            return Ok(None);
        }
        let asset = images::checked(std::mem::take(&mut self.bytes))?;
        vault.issue(self.epoch, asset).map(Some)
    }
}
