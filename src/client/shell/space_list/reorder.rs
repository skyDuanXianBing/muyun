use super::projection::{blocks, Block, Colors};
use crate::api::schema::{Method, WorkspaceMoveBlockParams, WorkspaceMoveParams};
use crate::client::shell::*;

/// Translate a visible insertion slot to the underlying snapshot coordinate.
/// Never infer a bucket tail from the last *screen* card. A tree's first raw
/// member can be a child: inserting before the parent alone would split the tree.
/// Slots sit on the blank line that ends the previous item.
pub(in crate::client::shell) fn grouped_drop<'a>(
    state: &'a ClientShellState,
    source: &str,
    point: (u16, u16),
    colors: Colors<'_>,
) -> Option<GroupSlot<'a>> {
    if state.history_at(point)
        || !contains(state.hits.workspace_body, point)
        || contains(state.hits.workspace_scrollbar, point)
        || state
            .hits
            .color_headers
            .iter()
            .any(|h| contains(h.rect, point))
        || state.hits.machines.iter().any(|h| contains(h.rect, point))
    {
        return None;
    }
    let s = state.snapshot.as_deref()?;
    let mut blocks = blocks(s, Some(colors.tags));
    let source_block = blocks
        .iter()
        .position(|b| s.workspaces[b.root].workspace_id == source)?;
    let src = &blocks[source_block];
    if src.tag.is_some_and(|t| colors.collapsed.contains(&t))
        || s.workspaces[src.root]
            .worktree
            .as_ref()
            .is_some_and(|w| w.is_linked_worktree)
    {
        return None;
    }
    let mut membership = HashMap::new();
    for (bi, b) in blocks.iter().enumerate() {
        for &i in &b.members {
            membership.insert(s.workspaces[i].workspace_id.as_str(), bi);
        }
    }
    let same: Vec<_> = blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| b.tag == src.tag)
        .map(|(i, _)| i)
        .collect();
    let source_pos = same.iter().position(|&i| i == source_block)?;
    let hits = &state.hits.workspaces;
    let at = hits.iter().find(|h| contains(h.rect, point));
    if at.is_some_and(|h| {
        !h.endpoint_id.is_local()
            || membership
                .get(h.workspace_id.as_str())
                .is_none_or(|&i| blocks[i].tag != src.tag)
    }) {
        return None;
    }
    let visible: HashMap<_, _> = hits
        .iter()
        .filter(|h| h.endpoint_id.is_local())
        .map(|h| (h.workspace_id.as_str(), h.rect))
        .collect();
    let mut slots = Vec::new();
    for (pos, &bi) in same.iter().enumerate() {
        let b = &blocks[bi];
        let root = &s.workspaces[b.root];
        if root.worktree.as_ref().is_some_and(|t| t.is_linked_worktree) {
            continue;
        }
        if let Some(rect) = visible.get(root.workspace_id.as_str()) {
            slots.push((pos, rect.y.saturating_sub(1)));
        }
        let last = b.entries(s, &state.collapsed_groups).last()?.index;
        if let Some(rect) = visible.get(s.workspaces[last].workspace_id.as_str()) {
            let id = &s.workspaces[last].workspace_id;
            if let Some(line) = state.project_end_line(id, rect.bottom().saturating_sub(1)) {
                slots.push((pos + 1, line));
            }
        }
    }
    let (pos, row) = slots
        .into_iter()
        .min_by_key(|&(_, r)| point.1.abs_diff(r))?;
    // Empty space is a slot only at a real gap/edge, not an invisible block.
    if (at.is_none() && point.1.abs_diff(row) > state.config.spaces.row_gap.max(1))
        || at.is_some_and(|h| h.indented && point.1 != row)
        || pos == source_pos
        || pos == source_pos + 1
    {
        return None;
    }
    let before_block = same.get(pos).copied().or_else(|| {
        let tail = *same.last()?;
        ((tail + 1)..blocks.len()).find(|&i| {
            i != source_block
                && !s.workspaces[blocks[i].root]
                    .worktree
                    .as_ref()
                    .is_some_and(|t| t.is_linked_worktree)
        })
    });
    let before_index = before_block.map(|i| blocks[i].first);
    Some(GroupSlot {
        snapshot: s,
        source: blocks.swap_remove(source_block),
        before: before_index,
        row,
    })
}

pub(in crate::client::shell) struct GroupSlot<'a> {
    snapshot: &'a ClientShellSnapshot,
    source: Block,
    before: Option<usize>,
    row: u16,
}
impl GroupSlot<'_> {
    fn before_id(&self) -> Option<String> {
        self.before
            .map(|i| self.snapshot.workspaces[i].workspace_id.clone())
    }
    pub(in crate::client::shell) fn indicator(&self) -> (Option<String>, u16) {
        (self.before_id(), self.row)
    }
    pub(in crate::client::shell) fn method(&self) -> Method {
        let src = &self.source;
        let spaces = &self.snapshot.workspaces;
        if src.members.len() > 1 {
            Method::WorkspaceMoveBlock(WorkspaceMoveBlockParams {
                workspace_ids: std::iter::once(src.root)
                    .chain(src.members.iter().copied().filter(|&i| i != src.root))
                    .map(|i| spaces[i].workspace_id.clone())
                    .collect(),
                before_workspace_id: self.before_id(),
            })
        } else {
            Method::WorkspaceMove(WorkspaceMoveParams {
                workspace_id: spaces[src.root].workspace_id.clone(),
                insert_index: self.before.unwrap_or(spaces.len()),
            })
        }
    }
}
