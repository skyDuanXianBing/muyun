//! The private pipe only starts work and polls bounded replies. No Docker,
//! decompression or image reads on the subscription loop.
use super::*;
use std::{thread::JoinHandle, time::Duration};
pub(super) const TEXT: usize = 64 * 1024;
const IMAGE_PART: usize = 512 * 1024;
struct Task {
    binding: String,
    token: String,
    image: bool,
    total: usize,
    offset: usize,
    started: Instant,
    worker: Option<JoinHandle<Result<String>>>,
    data: String,
}
#[derive(Default)]
pub(in crate::history::reader) struct Queue {
    tasks: HashMap<String, Task>,
    cursors: VecDeque<(String, String, usize)>,
}
impl Queue {
    pub(in crate::history::reader) fn clear(&mut self) {
        self.cursors.clear();
        self.tasks
            .retain(|_, t| t.worker.as_ref().is_some_and(|w| !w.is_finished()));
    }
    pub(in crate::history::reader) fn request(
        &mut self,
        view: &Open,
        method: &str,
        p: &Value,
    ) -> Result<Value> {
        if p["sessionId"] != view.id || p["binding"] != view.binding {
            return Err(STALE);
        }
        self.tasks.retain(|_, t| {
            t.worker.as_ref().is_some_and(|w| !w.is_finished())
                || t.binding == view.binding && t.started.elapsed() < Duration::from_secs(30)
        });
        if method == "transcript.take" {
            return self.take(view, p["task"].as_str().ok_or(DENIED)?);
        }
        let token = p["ref"].as_str().ok_or(DENIED)?;
        let job = ReadJob::new(view, token, p)?;
        let image = job.grant.image;
        let total = job.grant.bytes as usize;
        let offset = match p.get("cursor") {
            None => 0,
            Some(c) if !image => self
                .cursors
                .iter()
                .find(|(key, id, _)| c == key && id == token)
                .map(|v| v.2)
                .ok_or(DENIED)?,
            _ => return Err(DENIED),
        };
        if self.tasks.len() >= 3 || self.tasks.values().filter(|t| t.image && image).count() >= 2 {
            return Err("busy");
        }
        let id = key().ok_or(DOWN)?;
        let worker = std::thread::Builder::new()
            .name("transcript-original".into())
            .spawn(move || job.read(offset))
            .map_err(|_| DOWN)?;
        self.tasks.insert(
            id.clone(),
            Task {
                binding: view.binding.clone(),
                token: token.into(),
                image,
                total,
                offset,
                started: Instant::now(),
                worker: Some(worker),
                data: String::new(),
            },
        );
        Ok(json!({"task":id}))
    }
    fn take(&mut self, view: &Open, id: &str) -> Result<Value> {
        let t = self
            .tasks
            .get(id)
            .filter(|t| t.binding == view.binding)
            .ok_or(DENIED)?;
        if !view.timeline.book.items.contains_key(&t.token)
            && !view.watch.pages.book.items.contains_key(&t.token)
        {
            self.tasks.remove(id);
            return Err("not_found");
        }
        if t.worker.as_ref().is_some_and(|w| !w.is_finished()) {
            return Ok(json!({"pending":true}));
        }
        let mut t = self.tasks.remove(id).ok_or(DENIED)?;
        if let Some(worker) = t.worker.take() {
            t.data = worker.join().map_err(|_| DOWN)??;
        }
        let n = if t.image { t.data.len() } else { t.total };
        if t.offset >= n {
            return Err(CHANGED);
        }
        if t.image {
            let end = (t.offset + IMAGE_PART).min(n);
            let reply = json!({"data":&t.data[t.offset..end],"more":end<n});
            if end < n {
                t.offset = end;
                self.tasks.insert(id.into(), t);
            }
            return Ok(reply);
        }
        let end = t.offset + t.data.len();
        let mut result = json!({"text":t.data,"totalBytes":n});
        if end < n {
            let next = if let Some((k, _, _)) = self
                .cursors
                .iter()
                .find(|(_, token, pos)| token == &t.token && *pos == end)
            {
                k.clone()
            } else {
                let k = key().ok_or(DOWN)?;
                if self.cursors.len() >= LIMIT {
                    self.cursors.pop_front();
                }
                self.cursors.push_back((k.clone(), t.token, end));
                k
            };
            result["next"] = next.into();
        }
        Ok(result)
    }
}
