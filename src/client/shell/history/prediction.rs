//! This is a client-only paint layer. Never edit the retained pane surface,
//! selection source, server framebuffer, or PTY until an explicit acceptance.
use super::*;
use crate::api::schema::{AcceptPredictionParams, AgentStatus, PredictionParams, TranscriptHint};
use unicode_segmentation::UnicodeSegmentation;

const POLL: Duration = Duration::from_millis(400);
const TTL: Duration = Duration::from_millis(1300);

#[derive(Debug, PartialEq)]
pub(in crate::client::shell) struct Ticket {
    epoch: u64,
    pane: String,
    index: usize,
    agent: usize,
    state_seq: u64,
    content: u64,
    sent: Instant,
}
struct Hint {
    ticket: Ticket,
    value: TranscriptHint,
    col: u16,
    row: u16,
    cols: u16,
}
#[derive(Default)]
pub(super) struct Prediction {
    epoch: u64,
    due: Option<Instant>,
    hint: Option<Hint>,
    painted: bool,
}
impl Prediction {
    pub(super) fn clear(&mut self) -> bool {
        self.epoch = self.epoch.wrapping_add(1);
        self.hint = None;
        std::mem::take(&mut self.painted)
    }
}

impl ClientShellState {
    fn prediction_surface_ready(&self) -> bool {
        self.active_endpoint_id.is_local()
            && self.outer_focused != Some(false)
            && self.mode == ClientShellMode::Terminal
            && self.copy_mode.is_none()
            && self.selection.is_none()
            && self.overlay.is_none()
            && self.popup_terminal_id.is_none()
            && !self.popup_pending
            && self.hits.popup.is_none()
            && self.visible_notification.is_none()
            && self.visible_endpoint_notice.is_none()
            && self.copy_feedback.is_none()
            && self.endpoint_error.is_none()
            && self.chrome_drag.is_none()
            && self.pane_mouse_gesture.is_none()
            && self.pane_scroll_in_flight.is_empty()
            && self.pane_scroll_queued.is_empty()
            && self.pane_surface_generation == self.active_snapshot_generation
    }
    fn prediction_matches(&self, t: &Ticket) -> bool {
        if !self.prediction_surface_ready()
            || self.history.prediction.epoch != t.epoch
            || t.sent.elapsed() > TTL
        {
            return false;
        }
        let (Some(snapshot), Some(surface)) =
            (self.snapshot.as_deref(), self.pane_surface.as_ref())
        else {
            return false;
        };
        snapshot.focused_pane_id.as_ref() == Some(&t.pane)
            && surface.projection_revision == snapshot.revision
            && snapshot.agents.get(t.agent).is_some_and(|a| {
                a.pane_id == t.pane
                    && a.state_change_seq == t.state_seq
                    && a.agent.as_deref() == Some("codex")
                    && matches!(a.agent_status, AgentStatus::Idle | AgentStatus::Done)
            })
            && surface.panes.get(t.index).is_some_and(|p| {
                p.focused && p.pane_id == t.pane && p.content_revision == t.content
            })
            && self.hits.panes.get(t.index).is_some_and(|h| {
                h.pane_id == t.pane && h.scroll.is_none_or(|m| m.offset_from_bottom == 0)
            })
    }
    pub(in crate::client::shell) fn clear_prediction(&mut self) -> bool {
        self.history.prediction.clear()
    }
    pub(in crate::client::shell) fn reset_prediction_paint(&mut self) {
        self.history.prediction.painted = false;
    }
    pub(in crate::client::shell) fn prediction_painted(&self) -> bool {
        self.history.prediction.painted
    }

    pub(crate) fn tick_prediction(&mut self, now: Instant, out: &mut ClientShellInput) {
        if self
            .history
            .prediction
            .hint
            .as_ref()
            .is_some_and(|h| !self.prediction_matches(&h.ticket))
        {
            out.repaint |= self.clear_prediction();
        }
        if self.history.prediction.due.is_some_and(|t| now < t) || !self.pending_requests.is_empty()
        {
            return;
        }
        self.history.prediction.due = Some(now + POLL);
        if !self.prediction_surface_ready()
            || self.history_endpoint("transcript.prediction").is_none()
            || self
                .history_endpoint("transcript.accept_prediction")
                .is_none()
        {
            return;
        }
        let (Some(s), Some(surface)) = (self.snapshot.as_deref(), self.pane_surface.as_ref())
        else {
            return;
        };
        let Some(id) = s.focused_pane_id.as_ref() else {
            return;
        };
        let Some((agent, a)) = s.agents.iter().enumerate().find(|(_, a)| {
            &a.pane_id == id
                && a.agent.as_deref() == Some("codex")
                && matches!(
                    a.agent_status,
                    AgentStatus::Idle | AgentStatus::Done | AgentStatus::Working
                )
        }) else {
            return;
        };
        let Some((index, p)) = surface
            .panes
            .iter()
            .enumerate()
            .find(|(_, p)| p.focused && &p.pane_id == id)
        else {
            return;
        };
        if surface.projection_revision != s.revision
            || !p.content_revision.is_multiple_of(2)
            || !self.hits.panes.get(index).is_some_and(|h| {
                &h.pane_id == id
                    && !h.inner_rect.is_empty()
                    && h.scroll.is_none_or(|m| m.offset_from_bottom == 0)
            })
        {
            return;
        }
        let ticket = Ticket {
            epoch: self.history.prediction.epoch,
            pane: id.clone(),
            index,
            agent,
            state_seq: a.state_change_seq,
            content: p.content_revision,
            sent: now,
        };
        self.push_endpoint_method_with_kind(
            Method::TranscriptPrediction(PredictionParams {
                pane_id: id.clone(),
                binding: None,
            }),
            PendingEndpointKind::History(Request::Prediction(ticket)),
            out,
        );
    }
    pub(super) fn complete_prediction(&mut self, ticket: Ticket, reply: Reply) -> bool {
        if !self.prediction_matches(&ticket) {
            return false;
        }
        let Ok(ResponseResult::TranscriptPrediction {
            suggestion: Some(value),
            column,
            row,
            cols,
        }) = reply
        else {
            return self.clear_prediction();
        };
        if value.id.len() != 64
            || !value.id.bytes().all(|c| c.is_ascii_hexdigit())
            || value.text.trim().is_empty()
            || value.text.len() > 1024
            || value.text.chars().any(char::is_control)
        {
            return self.clear_prediction();
        }
        let state = &mut self.history.prediction;
        let repaint = !state.painted
            || state.hint.as_ref().is_none_or(|h| {
                h.value != value
                    || (h.col, h.row, h.cols) != (column, row, cols)
                    || h.ticket.content != ticket.content
            });
        if repaint {
            state.painted = false;
        }
        state.hint = Some(Hint {
            ticket,
            value,
            col: column,
            row,
            cols,
        });
        repaint
    }
    pub(in crate::client::shell) fn paint_prediction(&mut self, frame: &mut FrameData) {
        let Some(h) = self.history.prediction.hint.as_ref() else {
            return;
        };
        if !self.prediction_matches(&h.ticket) {
            return;
        }
        let rect = self.hits.panes[h.ticket.index].inner_rect;
        self.history.prediction.painted = paint(frame, rect, h);
    }
    pub(in crate::client::shell) fn accept_prediction(
        &mut self,
        out: &mut ClientShellInput,
    ) -> bool {
        let Some(h) = &self.history.prediction.hint else {
            return false;
        };
        if !self.prediction_painted()
            || !self.prediction_matches(&h.ticket)
            || self
                .history_endpoint("transcript.accept_prediction")
                .is_none()
        {
            return false;
        }
        let params = AcceptPredictionParams {
            pane_id: h.ticket.pane.clone(),
            suggestion_id: h.value.id.clone(),
        };
        self.push_endpoint_method_with_kind(
            Method::TranscriptAcceptPrediction(params),
            PendingEndpointKind::History(Request::AcceptPrediction),
            out,
        )
    }
}

fn paint(frame: &mut FrameData, rect: Rect, h: &Hint) -> bool {
    if rect.width != h.cols
        || h.row >= rect.height
        || h.col < 2
        || h.col >= h.cols
        || rect.right() > frame.width
        || rect.bottom() > frame.height
    {
        return false;
    }
    let (x, y) = (rect.x + h.col, rect.y + h.row);
    if !frame
        .cursor
        .as_ref()
        .is_some_and(|c| c.visible && c.x == x && c.y == y)
    {
        return false;
    }
    let start = usize::from(y) * usize::from(frame.width) + usize::from(x);
    let remaining = usize::from(h.cols - h.col);
    // Never accept hidden text. Do not draw over normal-weight draft cells,
    // hyperlinks, menus, clipped glyphs or a moved cursor.
    if frame.cells[start - 2].symbol != "›"
        || !frame.cells[start - 1].symbol.trim().is_empty()
        || h.value.text.width() > remaining
    {
        return false;
    }
    let cells = &mut frame.cells[start..start + remaining];
    let dim = Modifier::DIM.bits();
    if cells.iter().any(|c| {
        c.hyperlink.is_some() || c.skip || (!c.symbol.trim().is_empty() && c.modifier & dim == 0)
    }) {
        return false;
    }
    let mut at = 0;
    for g in h.value.text.graphemes(true) {
        let width = g.width();
        if width == 0 || width > 2 || at + width > remaining {
            return false;
        }
        at += width;
    }
    for c in cells.iter_mut() {
        c.symbol.clear();
        c.symbol.push(' ');
        c.modifier = dim;
    }
    at = 0;
    for g in h.value.text.graphemes(true) {
        cells[at].symbol.clear();
        cells[at].symbol.push_str(g);
        at += g.width();
    }
    true
}
