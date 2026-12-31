//! Ephemeral presentation from the desktop. Never persisted by the reader,
//! never used for session identity, source selection, resume or submission.
use super::*;
impl Catalog {
    pub(in crate::history::reader) fn targets(&self, p: &Value) -> Result<Value> {
        let ids = p["ids"]
            .as_array()
            .filter(|a| a.len() <= 512)
            .ok_or("unsupported")?;
        let rows = ids
            .iter()
            .filter_map(|id| {
                let e = self.get(id.as_str()?).ok()?;
                Some(json!({"id":id,"projectId":e.project,"live":self.running.contains_key(&e.id),"source":e.public_source()}))
            })
            .collect::<Vec<_>>();
        Ok(json!({"items":rows}))
    }
    pub(super) fn decorate(&self, e: &Entry, row: &mut Value) {
        let flags = &self.attributes[&e.id];
        if let Some(title) = flags["title"].as_str() {
            row["title"] = title.into();
            row["renamed"] = true.into();
        }
        for key in ["pinned", "archived", "unread", "hidden"] {
            if flags[key] == true && (key != "hidden" || row["live"] != true) {
                row[key] = true.into()
            }
        }
    }
    fn matches_filter(&self, e: &Entry, filter: &Value) -> bool {
        let matches = |key: &str, value: &str| {
            filter[key]
                .as_array()
                .is_none_or(|a| a.is_empty() || a.iter().any(|v| v == value))
        };
        matches("sources", e.public_source())
            && matches(
                "states",
                self.running
                    .get(&e.id)
                    .and_then(Value::as_str)
                    .unwrap_or("ended"),
            )
    }
    pub(in crate::history::reader) fn page(
        &mut self,
        p: &Value,
        all: bool,
        hidden: bool,
    ) -> Result<Value> {
        let count = limit(p, if all { 2000 } else { 25 })?;
        let projects = if all {
            self.projects
                .iter()
                .map(|pr| pr.id.clone())
                .collect::<Vec<_>>()
        } else {
            vec![p["projectId"].as_str().ok_or("not_found")?.to_owned()]
        };
        let mut failed: Vec<&str> = vec![];
        let mut needs_window = false;
        for pid in &projects {
            if let Some(index) = self.index.get(pid) {
                failed.extend(index.failed.iter().copied());
                needs_window |= index.cc101_needs_window;
            }
        }
        failed.sort_unstable();
        failed.dedup();
        let mut archived = 0;
        let mut entries = vec![];
        for idx in projects.iter().filter_map(|pid| self.index.get(pid)) {
            for e in &idx.entries {
                let flags = &self.attributes[&e.id];
                if hidden != (flags["hidden"] == true && !self.running.contains_key(&e.id))
                    || !self.matches_filter(e, &p["filter"])
                {
                    continue;
                }
                if flags["archived"] == true {
                    archived += 1;
                }
                if hidden || (flags["archived"] == true) == (all || p["archived"] == true) {
                    entries.push(e)
                }
            }
        }
        if all {
            entries.sort_by_key(|e| (std::cmp::Reverse(e.record.updated_ms), &e.id));
            entries.dedup_by_key(|e| &e.id);
        } else if self.attributes.is_object() {
            entries.sort_by_key(|e| self.attributes[&e.id]["pinned"] != true);
        }
        let start = if let Some(cursor) = p["cursor"].as_str() {
            entries.iter().position(|e| e.id == cursor).ok_or(STALE)? + 1
        } else {
            0
        };
        let end = (start + count).min(entries.len());
        let mut out = json!({"items":entries[start..end].iter().map(|e|self.session(e)).collect::<Vec<_>>(),"total":entries.len(),"failed":failed,"archivedTotal":archived});
        if !all && !hidden && needs_window {
            out["cc101NeedsWindow"] = true.into();
        } else if !all && !hidden {
            if let Some(code) = self.index.get(&projects[0]).and_then(|idx| idx.cc101_error) {
                out["cc101Error"] = code.into()
            }
        }
        if end < entries.len() {
            out["next"] = entries[end - 1].id.clone().into()
        }
        Ok(out)
    }
    pub(super) fn searchable(&self, e: &Entry, query: &str) -> bool {
        let flags = &self.attributes[&e.id];
        (flags["hidden"] != true || self.running.contains_key(&e.id))
            && flags["title"]
                .as_str()
                .unwrap_or(&e.record.title)
                .to_lowercase()
                .contains(query)
    }
}
