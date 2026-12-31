use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Row {
    Session { index: usize, age: String },
    Message { text: String, retry: bool },
    More,
    Candidate { pane: String, label: String },
}

/// What a row says, without how it is drawn.
pub(in crate::client::shell) enum RowView<'a> {
    Session {
        title: &'a str,
        provider: &'a str,
        source: &'static str,
        age: &'a str,
    },
    Message {
        text: &'a str,
        retry: bool,
    },
    More,
    Candidate(&'a str),
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::client::shell) struct Hit {
    pub rect: Rect,
    // Epoch is unique to a Local boot/generation, workspace and expansion.
    pub(super) epoch: u64,
    version: u64,
    pub(super) index: usize,
}

fn age(now: i64, updated: i64) -> String {
    let minutes = now.saturating_sub(updated) / 60_000;
    match minutes {
        ..=0 => "刚刚".into(),
        1..=59 => format!("{minutes}分"),
        60..=1439 => format!("{}时", minutes / 60),
        1440..=525599 => format!("{}天", minutes / 1440),
        _ => format!("{}年", minutes / 525600),
    }
}

fn source(provider: &str) -> &'static str {
    match provider {
        "pi" => "Pi",
        "codex" => "Codex",
        "cc101" => "cc101",
        _ => "其他",
    }
}

fn message(text: impl Into<String>, retry: bool) -> Row {
    Row::Message {
        text: text.into(),
        retry,
    }
}

impl Panel {
    pub(super) fn prepare_rows(&mut self) {
        let mut rows = Vec::new();
        if let Some(page) = &self.list.page {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64;
            for (index, item) in page.items.iter().enumerate() {
                rows.push(Row::Session {
                    index,
                    age: age(now, item.updated_ms),
                });
                if self.opening.as_deref() == Some(&item.key) {
                    rows.push(message("正在打开…", false));
                }
                if let Some(choices) = self.choices.as_ref().filter(|c| c.key == item.key) {
                    rows.push(message("可能已在其他窗格打开", false));
                    for (pane, label) in &choices.panes {
                        rows.push(Row::Candidate {
                            pane: pane.clone(),
                            label: label.clone(),
                        });
                    }
                    rows.push(message("重新检查", true));
                }
            }
            let mut loading = false;
            for s in &page.sources {
                let provider = source(&s.provider);
                match s.status.as_str() {
                    "loading" => loading = true,
                    "ready" if s.reason.as_deref() == Some("results_limited") => {
                        rows.push(message(format!("{provider} 仅显示部分结果"), false))
                    }
                    "ready" => {}
                    _ => rows.push(message(format!("{provider} 暂时读不到，重试"), true)),
                }
            }
            if page.sources.is_empty() {
                rows.push(message("暂时读不到，点击重试", true));
            }
            if loading {
                rows.push(message("正在读取…", false));
            }
            if rows.is_empty() && self.list.error.is_none() {
                rows.push(message("暂无历史会话", false));
            }
            if page.next.is_some() && self.list.error.is_none() {
                rows.push(if self.list.loading_more() {
                    message("正在读取…", false)
                } else {
                    Row::More
                });
            }
        }
        if let Some(error) = self.list.error {
            rows.push(message(error, true));
        }
        if rows.is_empty() {
            rows.push(message("正在读取…", false));
        }
        if self.rows != rows {
            self.version = self.version.wrapping_add(1);
            self.rows = rows;
        }
    }

    fn row(&self, hit: &Hit) -> Option<&Row> {
        if hit.epoch != self.epoch || hit.version != self.version {
            return None;
        }
        self.rows.get(hit.index)
    }

    pub(super) fn key_at(&self, hit: &Hit) -> Option<String> {
        let Row::Session { index, .. } = self.row(hit)? else {
            return None;
        };
        Some(self.list.page.as_ref()?.items.get(*index)?.key.clone())
    }
    pub(super) fn index_for(&self, key: &str) -> Option<usize> {
        let page = self.list.page.as_ref()?;
        self.rows.iter().position(|row| match row {
            Row::Session { index, .. } => page.items[*index].key == key,
            _ => false,
        })
    }

    pub(in crate::client::shell) fn epoch(&self) -> u64 {
        self.epoch
    }

    pub(in crate::client::shell) fn workspace(&self) -> &str {
        &self.workspace
    }

    pub(in crate::client::shell) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(in crate::client::shell) fn hit(&self, index: usize, rect: Rect) -> Hit {
        Hit {
            rect,
            epoch: self.epoch,
            version: self.version,
            index,
        }
    }

    pub(in crate::client::shell) fn view(&self, index: usize) -> Option<RowView<'_>> {
        Some(match self.rows.get(index)? {
            Row::Session { index, age } => {
                let item = self.list.page.as_ref()?.items.get(*index)?;
                RowView::Session {
                    title: if item.title.trim().is_empty() {
                        "未命名会话"
                    } else {
                        &item.title
                    },
                    provider: &item.provider,
                    source: source(&item.provider),
                    age,
                }
            }
            Row::Message { text, retry } => RowView::Message {
                text,
                retry: *retry,
            },
            Row::More => RowView::More,
            Row::Candidate { label, .. } => RowView::Candidate(label),
        })
    }
}

impl ClientShellState {
    pub(in crate::client::shell) fn history_at(&self, point: (u16, u16)) -> bool {
        self.hits.history.iter().any(|h| contains(h.rect, point))
    }

    /// The blank line that ends a project: below its last session row, or
    /// `card_blank` when it shows none. `None` while that line is scrolled away.
    pub(in crate::client::shell) fn project_end_line(
        &self,
        workspace: &str,
        card_blank: u16,
    ) -> Option<u16> {
        let Some(panel) = self
            .history
            .shown(&self.active_endpoint_id)
            .iter()
            .find(|p| p.workspace == workspace)
        else {
            return Some(card_blank);
        };
        self.hits
            .history
            .iter()
            .find(|hit| hit.epoch == panel.epoch && hit.index + 1 == panel.rows.len())
            .map(|hit| hit.rect.bottom())
            .filter(|line| *line < self.hits.workspace_body.bottom())
    }

    pub(in crate::client::shell) fn press_history(&mut self, point: (u16, u16)) -> bool {
        let Some(hit) = self
            .hits
            .history
            .iter()
            .find(|hit| contains(hit.rect, point))
        else {
            return false;
        };
        self.history.press = Some((hit.clone(), true));
        true
    }

    pub(in crate::client::shell) fn handle_history_press(
        &mut self,
        mouse: crossterm::event::MouseEvent,
        outcome: &mut ClientShellInput,
    ) -> bool {
        use crossterm::event::{MouseButton, MouseEventKind::*};
        let Some((_, valid)) = &mut self.history.press else {
            return false;
        };
        match mouse.kind {
            Drag(MouseButton::Left) => {
                *valid = false;
                true
            }
            ScrollUp | ScrollDown | ScrollLeft | ScrollRight => {
                *valid = false;
                false
            }
            Down(_) => {
                self.history.press = None;
                false
            }
            Up(MouseButton::Left) => {
                let Some((hit, true)) = self.history.press.take() else {
                    return true;
                };
                if self.overlay.is_none()
                    && self.hits.history.contains(&hit)
                    && contains(hit.rect, (mouse.column, mouse.row))
                {
                    self.release_history(hit, outcome);
                }
                true
            }
            _ => false,
        }
    }

    fn release_history(&mut self, hit: Hit, outcome: &mut ClientShellInput) {
        self.reconcile_history();
        let Some(panel) = self.history.panel_mut(hit.epoch) else {
            return;
        };
        if panel.opening.is_some() {
            return;
        }
        let now = Instant::now();
        match panel.row(&hit).cloned() {
            Some(Row::Session { .. }) => {
                if let Some(key) = panel.key_at(&hit) {
                    self.open_history(hit.epoch, key, hit.index, now, outcome);
                }
                return;
            }
            Some(Row::Candidate { pane, .. }) => {
                panel.choices = None;
                panel.prepare_rows();
                if self
                    .snapshot
                    .as_ref()
                    .is_some_and(|s| s.panes.iter().any(|p| p.pane_id == pane))
                {
                    self.focus_or_activate(
                        ClientEndpointId::Local,
                        ClientEndpointFocusTarget::Pane(pane),
                        outcome,
                    );
                } else {
                    self.history_notice("窗格已关闭");
                }
                outcome.repaint = true;
                return;
            }
            Some(Row::More) => {
                panel.choices = None;
                panel.list.more(now);
            }
            Some(Row::Message { retry: true, .. }) => {
                panel.choices = None;
                panel.list.refresh(now);
            }
            _ => return,
        }
        panel.prepare_rows();
        outcome.repaint = true;
    }
}
