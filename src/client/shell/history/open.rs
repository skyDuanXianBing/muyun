use super::*;
use crate::api::schema::{HistoryOpenParams, HistoryOpened};

pub(super) struct Choices {
    pub key: String,
    pub panes: Vec<(String, String)>,
}

impl ClientShellState {
    pub(super) fn history_notice(&mut self, message: &'static str) {
        self.push_endpoint_notice(
            ClientEndpointNoticeKind::Rejected,
            "history.open",
            "历史会话",
            message,
        );
    }

    pub(super) fn open_history(
        &mut self,
        epoch: u64,
        key: String,
        index: usize,
        now: Instant,
        outcome: &mut ClientShellInput,
    ) {
        if self.history.opened_until.is_some_and(|until| now < until)
            || self
                .pending_requests
                .values()
                .any(|r| matches!(r.kind, PendingEndpointKind::History(Request::Open(_))))
        {
            return;
        }
        if self.history_endpoint("history.open").is_none() {
            self.history_notice("当前服务端不支持恢复会话");
            outcome.repaint = true;
            return;
        }
        let Some(panel) = self.history.panel(epoch) else {
            return;
        };
        let method = Method::HistoryOpen(HistoryOpenParams {
            workspace_id: panel.workspace.clone(),
            key: key.clone(),
        });
        if self.push_endpoint_method_with_kind(
            method,
            PendingEndpointKind::History(Request::Open(epoch)),
            outcome,
        ) {
            if let Some(panel) = self.history.panel_mut(epoch) {
                panel.opening = Some(key);
                panel.choices = None;
                panel.prepare_rows();
                self.history.reveal = Some((epoch, index + 1));
            }
            outcome.repaint = true;
        }
    }

    pub(super) fn complete_open(
        &mut self,
        epoch: u64,
        result: Reply,
        candidates: Vec<String>,
        now: Instant,
    ) -> bool {
        let Some(panel) = self.history.panel_mut(epoch) else {
            return false;
        };
        let Some(key) = panel.opening.take() else {
            return false;
        };
        panel.prepare_rows();
        let message = match result {
            Ok(ResponseResult::HistoryOpened(target))
                if matches!(target.disposition.as_str(), "created" | "focused")
                    && !target.pane_id.is_empty()
                    && !target.tab_id.is_empty()
                    && !target.workspace_id.is_empty() =>
            {
                // Server already performed the focus. Do not send a second focus
                // or overwrite a snapshot with a speculative local selection.
                self.history.opened_until = Some(now + Duration::from_millis(500));
                self.history.location = Some((target, now));
                self.reveal_opened_history();
                return true;
            }
            Err(error) => match error.code.as_deref() {
                Some("history_ambiguous") => {
                    let Some(s) = self.snapshot.as_deref() else {
                        return false;
                    };
                    let panes = candidates
                        .into_iter()
                        .filter_map(|id| {
                            let pane = s.panes.iter().find(|p| p.pane_id == id)?;
                            let workspace = s
                                .workspaces
                                .iter()
                                .find(|w| w.workspace_id == pane.workspace_id)?;
                            let tab = s.tabs.iter().find(|t| t.tab_id == pane.tab_id)?;
                            let number = s
                                .panes
                                .iter()
                                .filter(|p| p.tab_id == pane.tab_id)
                                .position(|p| p.pane_id == id)?
                                + 1;
                            Some((
                                id,
                                format!(
                                    "窗格 {number} · 标签 {} · {}",
                                    tab.number, workspace.label
                                ),
                            ))
                        })
                        .collect();
                    let index = panel.index_for(&key).unwrap_or_default();
                    panel.choices = Some(Choices { key, panes });
                    panel.prepare_rows();
                    self.history.reveal = Some((epoch, index + 2));
                    return true;
                }
                Some("history_stale") => {
                    panel.list.refresh(now);
                    "会话已失效，正在刷新"
                }
                Some("workspace_not_found") => "文件夹已失效",
                Some("history_launch_failed") => "启动失败，请检查工具",
                Some("endpoint_timeout" | "endpoint_cancelled") => "打开结果未知，请检查窗格",
                Some("endpoint_busy") => "服务端正忙，请稍后再试",
                _ => "暂时无法恢复会话",
            },
            _ => "未能确认打开结果，请检查窗格",
        };
        self.history_notice(message);
        true
    }

    pub(super) fn reveal_opened_history(&mut self) {
        let Some((
            HistoryOpened {
                workspace_id,
                tab_id,
                pane_id,
                ..
            },
            since,
        )) = &self.history.location
        else {
            return;
        };
        if since.elapsed() > Duration::from_secs(5) || !self.active_endpoint_id.is_local() {
            self.history.location = None;
        } else if self.snapshot.as_ref().is_some_and(|s| {
            s.focused_workspace_id.as_ref() == Some(workspace_id)
                && s.focused_tab_id.as_ref() == Some(tab_id)
                && s.focused_pane_id.as_ref() == Some(pane_id)
        }) {
            self.reveal_focused_workspace = true;
            self.reveal_focused_tab = true;
            self.history.location = None;
        }
    }
}
