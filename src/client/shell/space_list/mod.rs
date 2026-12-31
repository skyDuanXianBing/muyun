//! The expanded project tree: color tags, projects and their sessions as one item
//! stream. Both sidebar presentations measure, reveal and hit-test the same whole
//! items (not screen lines).
use crate::client::shell::*;
mod band;
mod header;
mod project;
mod projection;
mod reorder;
mod session;
pub(in crate::client::shell) use band::nested;
pub(in crate::client::shell) use header::{paint_header, HeaderHit};
pub(in crate::client::shell) use project::{paint_project, ProjectLook};
pub(in crate::client::shell) use projection::{items, locate, next_visible, Colors, Header, Item};
pub(in crate::client::shell) use reorder::grouped_drop;
pub(in crate::client::shell) use session::paint_session;

/// Headers, projects and machines: one line of text and the blank line under it.
/// Both belong to the item.
const ITEM_HEIGHT: u16 = 2;
/// Session lines are packed; one blank line that belongs to nothing ends the block.
const SESSION_HEIGHT: u16 = 1;

#[derive(Clone, Copy)]
pub(in crate::client::shell) enum Row {
    Machine(usize),
    Header {
        endpoint: usize,
        header: Header,
    },
    Card {
        endpoint: usize,
        entry: WorkspaceEntry,
        place: Place,
        expanded: bool,
    },
    /// `panel` indexes the slice of expanded projects given to `cards`.
    History {
        endpoint: usize,
        panel: usize,
        index: usize,
        place: Place,
    },
}

/// Where a project hangs in the tree. Its sessions line up with its name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::client::shell) struct Place {
    /// Color tag heading the group; `None` for projects outside any group.
    pub(in crate::client::shell) group: Option<workspace_colors::WorkspaceColorTag>,
    /// A linked worktree below its parent checkout.
    pub(in crate::client::shell) child: bool,
}

impl Place {
    /// Columns of the folder icon and of the text after it.
    fn columns(self, rect: Rect) -> (u16, u16) {
        let mut icon = rect.x.saturating_add(2);
        if self.group.is_some() {
            icon = icon.saturating_add(if rect.width < 30 { 2 } else { 3 });
        }
        if self.child {
            icon = icon.saturating_add(3);
        }
        (icon, icon.saturating_add(3))
    }
}

/// Text stops one column short of the item's right edge.
fn text_right(rect: Rect) -> u16 {
    rect.right().saturating_sub(1)
}

#[derive(Default)]
pub(in crate::client::shell) struct SpaceList {
    pub(in crate::client::shell) rows: Vec<Row>,
    heights: Vec<u16>,
    gaps: Vec<u16>,
}

impl SpaceList {
    pub(in crate::client::shell) fn machine(&mut self, endpoint: usize) {
        self.push(Row::Machine(endpoint), ITEM_HEIGHT);
    }

    fn push(&mut self, row: Row, height: u16) {
        if let (Some(last), Some(gap)) = (self.rows.last(), self.gaps.last_mut()) {
            match (last, &row) {
                (Row::History { .. }, Row::History { .. }) => *gap = 0,
                // Keep the bands of neighboring headers apart.
                (Row::Header { .. }, Row::Header { .. }) => *gap = 1,
                _ => {}
            }
        }
        self.gaps
            .push(u16::from(matches!(row, Row::History { .. })));
        self.rows.push(row);
        self.heights.push(height);
    }

    pub(in crate::client::shell) fn cards(
        &mut self,
        endpoint: usize,
        snapshot: &ClientShellSnapshot,
        collapsed: &HashSet<String>,
        config: &SpacesSidebarConfig,
        colors: Option<Colors<'_>>,
        panels: &[history::Panel],
    ) {
        let builtin = config.uses_builtin_layout();
        let mut group = None;
        for item in items(snapshot, collapsed, colors) {
            let entry = match item {
                Item::Header(header) => {
                    group = Some(header.tag);
                    self.push(Row::Header { endpoint, header }, ITEM_HEIGHT);
                    continue;
                }
                Item::Card { hidden: true, .. } => continue,
                Item::Card { entry, tag, .. } => {
                    group = group.filter(|group| tag == Some(*group));
                    entry
                }
            };
            if !entry.indented
                && matches!(self.rows.last(), Some(Row::Card {endpoint: prev, ..} | Row::History {endpoint: prev, ..}) if *prev == endpoint)
            {
                if let Some(gap) = self.gaps.last_mut() {
                    *gap = gap.saturating_add(config.row_gap);
                }
            }
            let workspace = &snapshot.workspaces[entry.index];
            // Only custom layouts can take more than one line of text.
            let height = if builtin || config.rows.len() <= 1 {
                ITEM_HEIGHT
            } else {
                let status = displayed_workspace_status(snapshot, workspace, collapsed);
                workspace_rows(workspace, status, entry.indented, config)
                    .len()
                    .max(1)
                    .saturating_add(1)
                    .min(u16::MAX as usize) as u16
            };
            let place = Place {
                group,
                child: entry.indented,
            };
            let panel = panels
                .iter()
                .position(|panel| panel.workspace() == workspace.workspace_id);
            self.push(
                Row::Card {
                    endpoint,
                    entry,
                    place,
                    expanded: panel.is_some(),
                },
                height,
            );
            if let Some(panel) = panel {
                for index in 0..panels[panel].len() {
                    self.push(
                        Row::History {
                            endpoint,
                            panel,
                            index,
                            place,
                        },
                        SESSION_HEIGHT,
                    );
                }
            }
        }
    }

    /// Row of this workspace, or of the collapsed header it is hidden under.
    pub(in crate::client::shell) fn position(
        &self,
        snapshot: &ClientShellSnapshot,
        workspace_id: &str,
    ) -> Option<usize> {
        self.rows.iter().position(|row| match row {
            Row::Card { entry, .. } => {
                snapshot.workspaces[entry.index].workspace_id == workspace_id
            }
            Row::Header { header, .. } => {
                header.collapsed
                    && header.focused
                    && snapshot.focused_workspace_id.as_deref() == Some(workspace_id)
            }
            Row::Machine(_) | Row::History { .. } => false,
        })
    }

    pub(in crate::client::shell) fn reveal_history(
        &self,
        body: Rect,
        panels: &[history::Panel],
        pending: &mut Option<(u64, usize)>,
    ) -> Option<usize> {
        if body.is_empty() {
            return None;
        }
        let (epoch, target) = pending.take()?;
        let pos = self.rows.iter().position(|r| {
            matches!(r, Row::History { panel, index, .. }
                if *index == target && panels[*panel].epoch() == epoch)
        })?;
        // In a very short panel prefer the owning card over an orphan first line.
        if target == 0 && self.heights[pos - 1] >= body.height {
            Some(pos - 1)
        } else {
            Some(pos)
        }
    }

    pub(in crate::client::shell) fn viewport<'a>(
        &'a self,
        body: Rect,
        scroll: &mut usize,
        reveal: Option<usize>,
        hits: &mut ShellHitMap,
    ) -> impl Iterator<Item = (&'a Row, Rect)> + 'a {
        if let Some(index) = reveal {
            *scroll = scroll::list_scroll_start_to_reveal(
                &self.heights,
                &self.gaps,
                body.height,
                *scroll,
                index,
            );
        }
        let metrics = scroll::list_scroll_metrics(&self.heights, &self.gaps, body.height, *scroll);
        hits.workspace_body = body;
        hits.workspace_max_scroll = metrics.max_offset_from_bottom;
        hits.workspace_scroll_metrics = Some(metrics);
        *scroll = metrics
            .max_offset_from_bottom
            .saturating_sub(metrics.offset_from_bottom);
        let scrollbar = metrics.max_offset_from_bottom > 0 && body.width > 1;
        if scrollbar {
            hits.workspace_scrollbar = Rect::new(body.right() - 1, body.y, 1, body.height);
        }
        let mut y = body.y;
        let width = body.width.saturating_sub(u16::from(scrollbar));
        self.rows
            .iter()
            .enumerate()
            .skip(*scroll)
            .take(metrics.viewport_rows)
            .map(move |(i, row)| {
                let height = self.heights[i].min(body.height);
                let rect = Rect::new(body.x, y, width, height);
                y = y.saturating_add(height).saturating_add(self.gaps[i]);
                (row, rect)
            })
    }
}

fn displayed_workspace_status(
    snapshot: &ClientShellSnapshot,
    workspace: &ClientShellWorkspace,
    collapsed_groups: &HashSet<String>,
) -> crate::api::schema::AgentStatus {
    let Some(worktree) = workspace
        .worktree
        .as_ref()
        .filter(|worktree| !worktree.is_linked_worktree)
    else {
        return workspace.agent_status;
    };
    if !collapsed_groups.contains(&worktree.key) {
        return workspace.agent_status;
    }
    snapshot
        .workspaces
        .iter()
        .filter(|candidate| {
            candidate.worktree.as_ref().is_some_and(|member| {
                member.key == worktree.key
                    && (member.is_linked_worktree
                        || candidate.workspace_id == workspace.workspace_id)
            })
        })
        .map(|candidate| candidate.agent_status)
        .max_by_key(|status| status_priority(*status))
        .unwrap_or(workspace.agent_status)
}

fn workspace_rows(
    workspace: &ClientShellWorkspace,
    status: crate::api::schema::AgentStatus,
    indented: bool,
    config: &SpacesSidebarConfig,
) -> Vec<Vec<crate::ui::ResolvedToken>> {
    let label = workspace_label(workspace, indented);
    let token_values = workspace.tokens.iter().cloned().collect::<HashMap<_, _>>();
    crate::ui::sidebar_space_rows(
        config,
        crate::ui::SpaceTokenContext {
            workspace: label,
            branch: workspace.branch.as_deref(),
            state_text: status_text(status),
            ahead_behind: workspace.git_ahead_behind,
            tokens: &token_values,
            suppress_git_details: indented,
        },
    )
}

/// A linked worktree goes by its branch unless it was renamed.
fn workspace_label(workspace: &ClientShellWorkspace, indented: bool) -> &str {
    if indented && !workspace.custom_label {
        workspace
            .branch
            .as_deref()
            .and_then(|branch| branch.strip_prefix("worktree/").or(Some(branch)))
            .unwrap_or(&workspace.label)
    } else {
        &workspace.label
    }
}

pub(in crate::client::shell) fn workspace_entries(
    snapshot: &ClientShellSnapshot,
    collapsed_groups: &HashSet<String>,
) -> Vec<WorkspaceEntry> {
    items(snapshot, collapsed_groups, None)
        .into_iter()
        .filter_map(|i| i.card().map(|(e, _)| e))
        .collect()
}
