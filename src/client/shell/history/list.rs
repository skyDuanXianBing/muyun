use super::*;
use crate::api::schema::HistoryListParams;

const STEP: usize = 5;
const PAGE_MAX: usize = 25;
const REFRESH: Duration = Duration::from_secs(5);

/// Only publish whole, revision-consistent prefixes. A refresh beyond one API
/// page is assembled offscreen while the previous prefix stays clickable.
pub(super) struct List {
    pub page: Option<HistoryPage>,
    pub sequence: u64,
    pub error: Option<&'static str>,
    pub reveal: Option<usize>,
    due: Option<Instant>,
    goal: usize,
    more_from: Option<usize>,
    staging: Option<HistoryPage>,
}

impl List {
    pub fn new(now: Instant) -> Self {
        Self {
            sequence: 0,
            page: None,
            error: None,
            reveal: None,
            due: Some(now),
            goal: STEP,
            more_from: None,
            staging: None,
        }
    }

    pub fn refresh(&mut self, now: Instant) {
        self.sequence = self.sequence.wrapping_add(1);
        self.staging = None;
        self.error = None;
        self.due = Some(now);
    }

    pub fn more(&mut self, now: Instant) {
        if self.more_from.is_some() {
            return;
        }
        if let Some(page) = self.page.as_ref().filter(|p| p.next.is_some()) {
            self.sequence = self.sequence.wrapping_add(1);
            self.goal = page.items.len() + STEP;
            self.more_from = Some(page.items.len());
            self.staging = Some(page.clone());
            self.due = Some(now);
            self.error = None;
        }
    }

    pub fn loading_more(&self) -> bool {
        self.more_from.is_some()
    }

    /// When the pending read became due, if it already is.
    pub fn due_since(&self, now: Instant) -> Option<Instant> {
        self.due.filter(|due| *due <= now)
    }

    pub fn params(&self, workspace: &str) -> HistoryListParams {
        let offset = self.staging.as_ref().map_or(0, |p| p.items.len());
        HistoryListParams {
            workspace_id: workspace.to_owned(),
            limit: Some(self.goal.saturating_sub(offset).clamp(1, PAGE_MAX) as u8),
            cursor: self.staging.as_ref().and_then(|p| p.next.clone()),
        }
    }

    fn fail(&mut self, message: &'static str) -> bool {
        self.error = Some(message);
        self.staging = None;
        self.more_from = None;
        self.due = None;
        true
    }

    pub fn accept(&mut self, reply: Reply, workspace: &str, now: Instant) -> bool {
        let mut next = match reply {
            Ok(ResponseResult::HistoryPage(p)) if p.workspace_id == workspace => p,
            Err(e) => match e.code.as_deref() {
                Some("history_stale") if self.staging.is_some() => {
                    self.refresh(now);
                    return false;
                }
                Some("endpoint_busy") => {
                    self.due = Some(now + Duration::from_millis(500));
                    return false;
                }
                Some("workspace_not_found") => return self.fail("文件夹已失效"),
                Some("endpoint_timeout") => return self.fail("读取超时，点击重试"),
                _ => return self.fail("暂时读不到，点击重试"),
            },
            _ => return self.fail("暂时读不到，点击重试"),
        };
        if let Some(mut prefix) = self.staging.take() {
            if prefix.revision != next.revision {
                self.refresh(now);
                return false;
            }
            if next.next.is_some() && (next.items.is_empty() || next.next == prefix.next) {
                return self.fail("分页失效，点击重试");
            }
            prefix.items.append(&mut next.items);
            next.items = prefix.items;
        } else if let Some(current) = self.page.as_ref().filter(|p| {
            p.revision == next.revision
                && p.items.len() > next.items.len()
                && (p.items.len() == self.goal || p.next.is_none())
        }) {
            // The revision covers the entire projection. Do not refetch every
            // cursor of an unchanged many-page list on every timer tick.
            next.items.clone_from(&current.items);
            next.next.clone_from(&current.next);
        }
        if next.items.len() < self.goal && next.next.is_some() {
            self.staging = Some(next);
            self.due = Some(now);
            return false;
        }
        let refining = next.sources.iter().any(|s| s.status == "loading");
        self.due = Some(
            now + if refining {
                Duration::from_millis(500)
            } else {
                REFRESH
            },
        );
        self.error = None;
        self.reveal = self
            .more_from
            .take()
            .map(|i| i.min(next.items.len().saturating_sub(1)));
        self.page = Some(next);
        true
    }
}
