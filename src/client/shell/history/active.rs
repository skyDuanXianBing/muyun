//! Enrich only the visible Local agent rows. No session locator or process id
//! is exposed to the TUI: the server owns that association.
use super::*;
use crate::api::schema::HistoryActiveParams;
use crate::config::AgentSidebarToken;
use crate::protocol::ClientShellAgent;

const MAX_BATCH: usize = 32;
const DEBOUNCE: Duration = Duration::from_millis(250);
const INTERVAL: Duration = Duration::from_secs(5);

struct Binding {
    workspace: String,
    tab: String,
    tool: Option<String>,
    name: Option<String>,
    window: Option<String>,
    seq: u64,
    title: Option<String>,
}

impl Binding {
    fn matches(&self, a: &ClientShellAgent) -> bool {
        self.workspace == a.workspace_id
            && self.tab == a.tab_id
            && self.tool == a.agent
            && self.name == a.name
            && self.window == a.terminal_title_stripped
            && self.seq == a.state_change_seq
    }
}

#[derive(Default)]
pub(in crate::client::shell) struct Titles {
    pub(in crate::client::shell) enabled: bool,
    generation: Option<u64>,
    epoch: u64,
    visible: Vec<String>,
    bindings: HashMap<String, Binding>,
    due: Option<Instant>,
    offset: usize,
}

impl Titles {
    pub(in crate::client::shell) fn get(&self, agent: &ClientShellAgent) -> Option<&str> {
        self.bindings
            .get(&agent.pane_id)
            .filter(|b| b.matches(agent))?
            .title
            .as_deref()
    }

    pub(super) fn reset(&mut self) {
        self.enabled = false;
        self.epoch = self.epoch.wrapping_add(1);
        self.bindings.clear();
        self.visible.clear();
        self.offset = 0;
        self.due = None;
    }

    pub(super) fn snapshot(&mut self, generation: Option<u64>, s: &ClientShellSnapshot) {
        if self.generation != generation {
            self.reset();
            self.generation = generation;
        }
        if self.bindings.is_empty() {
            return;
        }
        // Invalidate before another frame or late reply can attach an old
        // title to a closed pane, changed tool, tab or new activity sequence.
        let unchanged = s
            .agents
            .iter()
            .filter(|a| self.bindings.get(&a.pane_id).is_some_and(|b| b.matches(a)))
            .count();
        if unchanged != self.bindings.len() {
            self.bindings
                .retain(|id, b| s.agents.iter().any(|a| a.pane_id == *id && b.matches(a)));
            self.visible.clear();
            self.epoch = self.epoch.wrapping_add(1);
        }
    }

    fn observe(
        &mut self,
        hits: &ShellHitMap,
        s: &ClientShellSnapshot,
        config: &ClientShellConfig,
        now: Instant,
    ) {
        let ids = hits.agents.iter().map(|(_, id)| id).chain(
            hits.endpoint_agents
                .iter()
                .filter(|(_, ep, _)| ep.is_local())
                .map(|(_, _, id)| id),
        );
        if self.visible.iter().eq(ids.clone())
            && (!self.visible.is_empty() || self.bindings.is_empty())
        {
            return;
        }
        self.visible = ids.cloned().collect();
        self.epoch = self.epoch.wrapping_add(1);
        self.offset = 0;
        self.due = Some(now + DEBOUNCE);
        self.bindings.retain(|id, _| self.visible.contains(id));
        for a in s
            .agents
            .iter()
            .filter(|a| self.visible.contains(&a.pane_id))
        {
            let tool = a
                .agent
                .as_deref()
                .and_then(crate::detect::parse_agent_label);
            if !config
                .agents
                .rows_for_agent(tool)
                .iter()
                .flatten()
                .any(|t| matches!(t.parts().0, AgentSidebarToken::SessionTitle))
            {
                self.bindings.remove(&a.pane_id);
                continue;
            }
            self.bindings
                .entry(a.pane_id.clone())
                .or_insert_with(|| Binding {
                    workspace: a.workspace_id.clone(),
                    tab: a.tab_id.clone(),
                    tool: a.agent.clone(),
                    name: a.name.clone(),
                    window: a.terminal_title_stripped.clone(),
                    seq: a.state_change_seq,
                    title: None,
                });
        }
    }

    fn batch(&mut self, now: Instant) -> Option<Vec<String>> {
        if self.bindings.is_empty() || self.due? > now {
            return None;
        }
        let ids: Vec<_> = self
            .visible
            .iter()
            .filter(|id| self.bindings.contains_key(*id))
            .skip(self.offset)
            .take(MAX_BATCH)
            .cloned()
            .collect();
        self.offset += ids.len();
        if self.offset >= self.bindings.len() {
            self.offset = 0;
        }
        (!ids.is_empty()).then_some(ids)
    }

    pub(super) fn accept(
        &mut self,
        epoch: u64,
        ids: Vec<String>,
        reply: Reply,
        now: Instant,
    ) -> bool {
        if epoch != self.epoch {
            return false;
        }
        let Ok(ResponseResult::HistoryActive(active)) = reply else {
            self.due = Some(now + Duration::from_secs(1));
            return false;
        };
        let mut changed = false;
        let mut checking = false;
        for id in ids {
            let Some(b) = self.bindings.get_mut(&id) else {
                continue;
            };
            let item = active
                .items
                .iter()
                .find(|it| it.pane_id == id && it.workspace_id == b.workspace);
            let ready = item.is_some_and(|it| it.status == "ready");
            checking |= !ready;
            let title = item
                .filter(|it| matches!(it.status.as_str(), "ready" | "checking" | "unavailable"))
                .and_then(|it| it.title.as_deref())
                .map(str::trim)
                .filter(|text| !text.is_empty() && !text.chars().any(char::is_control));
            // A short read failure must not erase the last known name. Binding
            // invalidation still wins on activity, ownership or endpoint changes.
            if !ready
                && item.is_none_or(|it| it.status != "ambiguous")
                && (title.is_none() || b.title.is_some())
            {
                continue;
            }
            let title = title.or(ready.then_some("未命名会话"));
            if b.title.as_deref() != title {
                b.title = title.map(str::to_owned);
                changed = true;
            }
        }
        self.due = Some(
            now + if self.offset != 0 {
                DEBOUNCE
            } else if checking {
                Duration::from_secs(1)
            } else {
                INTERVAL
            },
        );
        changed
    }
}

impl ClientShellState {
    pub(super) fn tick_titles(&mut self, now: Instant, outcome: &mut ClientShellInput) {
        if self.history_endpoint("history.active").is_none() || self.hits.agent_body.is_empty() {
            return;
        }
        let Some(snapshot) = self.snapshot.as_deref() else {
            return;
        };
        let titles = &mut self.history.titles;
        titles.enabled = true;
        titles.observe(&self.hits, snapshot, &self.config, now);
        if let Some(pane_ids) = titles.batch(now) {
            let request = Request::Active {
                epoch: titles.epoch,
                ids: pane_ids.clone(),
            };
            self.push_endpoint_method_with_kind(
                Method::HistoryActive(HistoryActiveParams { pane_ids }),
                PendingEndpointKind::History(request),
                outcome,
            );
        }
    }
}
