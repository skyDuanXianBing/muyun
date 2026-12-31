//! Local history is a client presentation, never part of the endpoint snapshot.
//! Only the event loop issues reads. Every expanded project owns its own panel;
//! at most one click intent waits for a focus change, and one read is in flight.
use super::*;
use crate::api::schema::{HistoryPage, Method, ResponseResult};
use std::time::{Duration, Instant};

mod active;
mod prediction;
pub(super) use active::Titles;
mod list;
mod open;
mod rows;
pub(super) use rows::{Hit, RowView};

type Reply = Result<ResponseResult, ClientShellEndpointError>;

#[derive(Debug)]
pub(super) enum Request {
    Prediction(prediction::Ticket),
    AcceptPrediction,
    /// Panel epoch and list sequence.
    List(u64, u64),
    /// Panel epoch.
    Open(u64),
    Active {
        epoch: u64,
        ids: Vec<String>,
    },
}

#[derive(Default)]
pub(super) struct History {
    epoch: u64,
    titles: Titles,
    prediction: prediction::Prediction,
    panels: Vec<Panel>,
    intent: Option<Intent>,
    /// Panel epoch and row to scroll into view on the next frame.
    reveal: Option<(u64, usize)>,
    press: Option<(Hit, bool)>,
    opened_until: Option<Instant>,
    location: Option<(crate::api::schema::HistoryOpened, Instant)>,
}

/// A click on another project: expand it once that focus change is confirmed.
struct Intent {
    boot: String,
    generation: Option<u64>,
    workspace: String,
    focus: Focus,
    since: Instant,
}

enum Focus {
    Activating,
    Waiting(String),
    Confirmed,
}

/// The sessions of one expanded project. The epoch is unique per expansion, so a
/// late reply or click can only ever reach the panel it was made for.
pub(super) struct Panel {
    epoch: u64,
    boot: String,
    generation: Option<u64>,
    workspace: String,
    cwd: String,
    list: list::List,
    rows: Vec<rows::Row>,
    version: u64,
    opening: Option<String>,
    choices: Option<open::Choices>,
}

impl Panel {
    /// Retire every hit and reply of this panel and read its sessions again.
    fn restart(&mut self, epoch: u64, list: list::List) {
        self.epoch = epoch;
        self.list = list;
        self.opening = None;
        self.choices = None;
        self.prepare_rows();
    }
}

impl History {
    /// The panels to draw. Sessions belong to Local, so none show elsewhere.
    pub(super) fn shown(&self, active: &ClientEndpointId) -> &[Panel] {
        if active.is_local() {
            &self.panels
        } else {
            &[]
        }
    }

    pub(super) fn titles(&self) -> &Titles {
        &self.titles
    }

    /// Everything a frame needs: agent titles, the panels to draw and the pending
    /// reveal, which drawing consumes.
    pub(super) fn presentation(
        &mut self,
        active: &ClientEndpointId,
    ) -> (&Titles, &[Panel], &mut Option<(u64, usize)>) {
        let panels = if active.is_local() {
            self.panels.as_slice()
        } else {
            &[]
        };
        (&self.titles, panels, &mut self.reveal)
    }

    fn next_epoch(&mut self) -> u64 {
        self.epoch = self.epoch.wrapping_add(1);
        self.epoch
    }

    fn panel(&self, epoch: u64) -> Option<&Panel> {
        self.panels.iter().find(|p| p.epoch == epoch)
    }

    fn panel_mut(&mut self, epoch: u64) -> Option<&mut Panel> {
        self.panels.iter_mut().find(|p| p.epoch == epoch)
    }

    fn panel_for(&self, workspace: &str) -> Option<&Panel> {
        self.panels.iter().find(|p| p.workspace == workspace)
    }

    fn invalidate_press(&mut self) {
        if let Some((_, valid)) = &mut self.press {
            *valid = false;
        }
    }

    fn close(&mut self) {
        self.panels.clear();
        self.intent = None;
        self.reveal = None;
        self.invalidate_press();
    }

    pub(super) fn disconnect(&mut self) {
        self.prediction.clear();
        self.close();
        self.titles.reset();
        self.opened_until = None;
        self.location = None;
    }

    /// Requests in flight were just dropped. Keep the expanded projects, but let
    /// nothing from the previous projection reach them.
    pub(super) fn reset_projection(&mut self) {
        self.prediction.clear();
        self.titles.reset();
        self.location = None;
        self.reveal = None;
        self.invalidate_press();
        // A switch *to* Local resets projection before activation commits.
        if !self
            .intent
            .as_ref()
            .is_some_and(|i| matches!(i.focus, Focus::Activating))
        {
            self.intent = None;
        }
        let now = Instant::now();
        for panel in &mut self.panels {
            self.epoch = self.epoch.wrapping_add(1);
            let mut list = std::mem::replace(&mut panel.list, list::List::new(now));
            list.refresh(now);
            panel.restart(self.epoch, list);
        }
    }

    pub(super) fn track_focus(&mut self, workspace: &str, id: &str) {
        if let Some(intent) = &mut self.intent {
            if intent.workspace != workspace {
                self.intent = None;
            } else if matches!(intent.focus, Focus::Activating) {
                intent.focus = Focus::Waiting(id.to_owned());
            }
        }
    }

    pub(super) fn complete_focus(&mut self, id: &str, success: bool) {
        if let Some(intent) = &mut self.intent {
            if matches!(&intent.focus, Focus::Waiting(expected) if expected == id) {
                if success {
                    intent.focus = Focus::Confirmed;
                } else {
                    self.intent = None;
                }
            }
        }
    }

    fn expand(&mut self, snapshot: &ClientShellSnapshot, generation: Option<u64>, id: &str) {
        if let Some(epoch) = self.panel_for(id).map(|p| p.epoch) {
            self.reveal = Some((epoch, 0));
            return;
        }
        let Some(workspace) = snapshot.workspaces.iter().find(|w| w.workspace_id == id) else {
            return;
        };
        let epoch = self.next_epoch();
        let mut panel = Panel {
            epoch,
            boot: snapshot.boot_id.clone(),
            generation,
            workspace: id.to_owned(),
            cwd: workspace.new_workspace_cwd.clone(),
            list: list::List::new(Instant::now()),
            rows: Vec::new(),
            version: 0,
            opening: None,
            choices: None,
        };
        panel.prepare_rows();
        self.panels.push(panel);
        self.reveal = Some((epoch, 0));
    }

    fn collapse(&mut self, id: &str) -> bool {
        let before = self.panels.len();
        self.panels.retain(|p| p.workspace != id);
        self.panels.len() != before
    }
}

/// The Local endpoint, if it can serve `method` to this client.
fn source<'a>(
    config: &ClientShellConfig,
    endpoints: &'a [ClientShellEndpoint],
    method: &str,
) -> Option<&'a ClientShellEndpoint> {
    if config.keybinding_source != ClientShellKeybindingSource::Local {
        return None;
    }
    endpoints.iter().find(|ep| {
        ep.endpoint_id.is_local()
            && ep.status == ClientEndpointStatus::Online
            && ep.methods.as_ref().is_some_and(|m| m.contains(method))
    })
}

impl ClientShellState {
    fn history_endpoint(&self, method: &str) -> Option<&ClientShellEndpoint> {
        source(&self.config, &self.endpoints, method)
    }

    pub(super) fn history_card_click(
        &mut self,
        press: &ClientWorkspacePress,
        outcome: &mut ClientShellInput,
    ) -> bool {
        self.history.intent = None;
        if !press.endpoint_id.is_local() || self.sidebar_collapsed || self.mobile_layout_active() {
            return false;
        }
        let Some((snapshot, generation)) = source(&self.config, &self.endpoints, "history.list")
            .and_then(|ep| Some((ep.snapshot.as_deref()?, ep.snapshot_generation)))
        else {
            return false;
        };
        let id = &press.workspace_id;
        if !snapshot.workspaces.iter().any(|w| &w.workspace_id == id) {
            return true;
        }
        let local = self.active_endpoint_id.is_local();
        let current = local
            && snapshot.focused_workspace_id.as_ref() == Some(id)
            && !self
                .pending_requests
                .values()
                .any(|r| r.method_name == "workspace.focus");
        outcome.repaint = true;
        // Sessions are only shown while Local is active, so elsewhere the folder
        // icon has nothing to unfold and acts like the rest of the row.
        if current || (press.on_expander && local) {
            if !self.history.collapse(id) {
                self.history.expand(snapshot, generation, id);
            }
            if !press.on_expander {
                // Preserve cancellation of a pending handoff without a redundant workspace.focus.
                self.activate_endpoint(ClientEndpointId::Local, outcome);
            }
            return true;
        }
        self.history.intent = Some(Intent {
            boot: snapshot.boot_id.clone(),
            generation,
            workspace: id.clone(),
            focus: Focus::Activating,
            since: Instant::now(),
        });
        if !self.focus_or_activate(
            ClientEndpointId::Local,
            ClientEndpointFocusTarget::Workspace(id.clone()),
            outcome,
        ) || outcome.actions.is_empty()
        {
            self.history.intent = None;
        }
        true
    }

    pub(crate) fn history_activation_complete(&mut self) {
        let local = self.active_endpoint_id.is_local();
        if let Some(intent) = &mut self.history.intent {
            if matches!(intent.focus, Focus::Activating) {
                if local {
                    intent.focus = Focus::Confirmed;
                    self.reconcile_history();
                } else {
                    self.history.intent = None;
                }
            }
        }
    }

    pub(crate) fn cancel_history_activation(&mut self) {
        if self
            .history
            .intent
            .as_ref()
            .is_some_and(|i| matches!(i.focus, Focus::Activating))
        {
            self.history.intent = None;
        }
    }

    pub(super) fn history_snapshot(&mut self) {
        if let Some(snapshot) = &self.snapshot {
            self.history
                .titles
                .snapshot(self.active_snapshot_generation, snapshot);
        }
        self.reconcile_history();
    }

    /// Drop panels whose project is gone, reload those whose directory moved and
    /// expand a clicked project once its focus is authoritative.
    pub(super) fn reconcile_history(&mut self) {
        self.history.titles.enabled =
            self.active_endpoint_id.is_local() && self.history_endpoint("history.active").is_some();
        self.reveal_opened_history();
        if self.history.panels.is_empty() && self.history.intent.is_none() {
            return;
        }
        let Some((snapshot, generation)) = source(&self.config, &self.endpoints, "history.list")
            .and_then(|ep| Some((ep.snapshot.as_deref()?, ep.snapshot_generation)))
        else {
            self.history.close();
            return;
        };
        let cwd = |boot: &str, gen: Option<u64>, id: &str| {
            (boot == snapshot.boot_id && gen == generation)
                .then(|| snapshot.workspaces.iter().find(|w| w.workspace_id == id))
                .flatten()
                .map(|w| &w.new_workspace_cwd)
        };
        let history = &mut self.history;
        history
            .panels
            .retain(|p| cwd(&p.boot, p.generation, &p.workspace).is_some());
        for panel in &mut history.panels {
            if let Some(next) =
                cwd(&panel.boot, panel.generation, &panel.workspace).filter(|c| **c != panel.cwd)
            {
                panel.cwd.clone_from(next);
                history.epoch = history.epoch.wrapping_add(1);
                panel.restart(history.epoch, list::List::new(Instant::now()));
            }
        }
        let Some(intent) = &history.intent else {
            return;
        };
        if cwd(&intent.boot, intent.generation, &intent.workspace).is_none() {
            history.intent = None;
        } else if matches!(intent.focus, Focus::Confirmed)
            && self.active_endpoint_id.is_local()
            && self.snapshot.as_ref().is_some_and(|s| {
                s.boot_id == intent.boot
                    && s.focused_workspace_id.as_ref() == Some(&intent.workspace)
            })
        {
            let id = intent.workspace.clone();
            history.intent = None;
            history.expand(snapshot, generation, &id);
        }
    }

    /// The expanded project most overdue for a read, among those on screen.
    fn due_panel(&self, now: Instant) -> Option<&Panel> {
        if self.hits.workspace_body.is_empty() {
            return None;
        }
        self.history
            .panels
            .iter()
            .filter(|p| p.opening.is_none() && p.choices.is_none())
            .filter_map(|p| p.list.due_since(now).map(|due| (due, p)))
            .filter(|(_, p)| {
                self.history.reveal.is_some_and(|(e, _)| e == p.epoch) || self.history_on_screen(p)
            })
            .min_by_key(|(due, _)| *due)
            .map(|(_, p)| p)
    }

    fn history_on_screen(&self, panel: &Panel) -> bool {
        self.hits.history.iter().any(|h| h.epoch == panel.epoch)
            || self
                .hits
                .workspaces
                .iter()
                .any(|w| w.endpoint_id.is_local() && w.workspace_id == panel.workspace)
    }

    pub(crate) fn tick_history(&mut self, now: Instant, outcome: &mut ClientShellInput) {
        if let Some(intent) = &self.history.intent {
            if now.saturating_duration_since(intent.since) > Duration::from_secs(60) {
                self.history.intent = None;
            } else {
                self.reconcile_history();
                outcome.repaint |= self.history.reveal.is_some();
            }
        }
        if !self.active_endpoint_id.is_local()
            || !self.pending_requests.is_empty()
            || self.sidebar_collapsed
            || (self.hits.workspace_body.is_empty() && self.hits.agent_body.is_empty())
            || self.chrome_drag.is_some()
            || self.workspace_press.is_some()
            || self.history.press.is_some()
        {
            return;
        }
        if let Some((params, request)) = self.due_panel(now).map(|p| {
            (
                p.list.params(&p.workspace),
                Request::List(p.epoch, p.list.sequence),
            )
        }) {
            self.push_endpoint_method_with_kind(
                Method::HistoryList(params),
                PendingEndpointKind::History(request),
                outcome,
            );
            return;
        }
        self.tick_titles(now, outcome);
    }

    pub(super) fn complete_history(
        &mut self,
        request: Request,
        reply: Reply,
        candidates: Vec<String>,
    ) -> bool {
        self.reconcile_history();
        match request {
            Request::Prediction(ticket) => self.complete_prediction(ticket, reply),
            Request::AcceptPrediction => false,
            Request::Active { epoch, ids } => {
                self.history
                    .titles
                    .accept(epoch, ids, reply, Instant::now())
            }
            Request::List(epoch, sequence) => self.complete_list(epoch, sequence, reply),
            Request::Open(epoch) => self.complete_open(epoch, reply, candidates, Instant::now()),
        }
    }

    fn complete_list(&mut self, epoch: u64, sequence: u64, reply: Reply) -> bool {
        let above = self.history_above_view(epoch);
        let Some(panel) = self.history.panel_mut(epoch) else {
            return false;
        };
        if sequence != panel.list.sequence || panel.opening.is_some() {
            return false;
        }
        let previous = panel.version;
        let length = panel.rows.len();
        let revision = panel.list.page.as_ref().map(|p| p.revision.clone());
        let anchor = self
            .hits
            .history
            .first()
            .filter(|hit| hit.rect.y == self.hits.workspace_body.y)
            .and_then(|hit| Some((panel.key_at(hit)?, hit.index)));
        if !panel.list.accept(reply, &panel.workspace, Instant::now()) {
            return false;
        }
        if panel.list.page.as_ref().map(|p| &p.revision) != revision.as_ref() {
            panel.version = panel.version.wrapping_add(1);
        }
        panel.prepare_rows();
        if panel.version == previous && panel.list.reveal.is_none() {
            return false;
        }
        if let Some((key, old)) = anchor {
            if let Some(index) = panel.index_for(&key) {
                self.workspace_scroll = self
                    .workspace_scroll
                    .saturating_sub(old)
                    .saturating_add(index);
            } else {
                self.history.reveal = Some((epoch, 0));
            }
        } else if above {
            self.workspace_scroll = self
                .workspace_scroll
                .saturating_add(panel.rows.len())
                .saturating_sub(length);
        }
        if let Some(index) = self
            .history
            .panel_mut(epoch)
            .and_then(|p| p.list.reveal.take())
        {
            self.history.reveal = Some((epoch, index));
        }
        true
    }

    /// Whether a project scrolled off the top after asking for its sessions. New
    /// rows there would otherwise push the visible ones down.
    fn history_above_view(&self, epoch: u64) -> bool {
        let Some(panel) = self.history.panel(epoch) else {
            return false;
        };
        if self.history_on_screen(panel) {
            return false;
        }
        let card = self.hits.workspaces.first();
        let row = self.hits.history.first();
        let (endpoint, top) = match (card, row) {
            (card, Some(row)) if card.is_none_or(|c| row.rect.y < c.rect.y) => {
                match self.history.panel(row.epoch) {
                    Some(p) => (&ClientEndpointId::Local, p.workspace.as_str()),
                    None => return false,
                }
            }
            (Some(card), _) => (&card.endpoint_id, card.workspace_id.as_str()),
            _ => return false,
        };
        if !endpoint.is_local() {
            let position =
                |id: &ClientEndpointId| self.endpoints.iter().position(|ep| &ep.endpoint_id == id);
            return position(&ClientEndpointId::Local) < position(endpoint);
        }
        let Some(snapshot) = self.snapshot.as_deref() else {
            return false;
        };
        render::space_list::items(
            snapshot,
            &self.collapsed_groups,
            self.colors_for_navigation(endpoint),
        )
        .into_iter()
        .filter_map(|item| item.card())
        .filter(|(_, hidden)| !hidden)
        .map(|(entry, _)| snapshot.workspaces[entry.index].workspace_id.as_str())
        .find(|id| *id == top || *id == panel.workspace)
            == Some(panel.workspace.as_str())
    }
}
