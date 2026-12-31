use super::{
    band::{paint_band, text_lines},
    displayed_workspace_status, text_right, workspace_label, workspace_rows, Place,
};
use crate::api::schema::AgentStatus;
use crate::client::shell::{
    render::{display_width, put_text},
    workspace_colors::WorkspaceColorTag,
    *,
};
use crate::ui::truncate_end;
use ratatui::{
    style::Color,
    text::Line,
    widgets::{Paragraph, Widget},
};

/// Narrower rows show the status dot without its word.
const STATUS_TEXT_COLUMNS: u16 = 40;

/// Presentation facts of one project line that its snapshot does not carry.
pub(in crate::client::shell) struct ProjectLook {
    pub(in crate::client::shell) place: Place,
    pub(in crate::client::shell) expanded: bool,
    pub(in crate::client::shell) focused: bool,
    pub(in crate::client::shell) selected: bool,
    pub(in crate::client::shell) navigating: bool,
    pub(in crate::client::shell) dragged: bool,
    pub(in crate::client::shell) stale: bool,
    pub(in crate::client::shell) tag: Option<WorkspaceColorTag>,
}

impl ProjectLook {
    fn background(&self, palette: &Palette) -> Option<Color> {
        if self.selected {
            Some(sidebar::workspace_selection_background(palette))
        } else if self.dragged {
            Some(palette.surface1)
        } else if self.focused && !self.navigating {
            Some(workspace_colors::focused_card_background(self.tag, palette))
        } else if self.focused {
            Some(sidebar::workspace_active_background(
                palette,
                self.navigating,
            ))
        } else {
            None
        }
    }
}

/// Draw a project inside `rect` and return its hit area. `hit` is the full-width
/// item, which can be wider than the nested `rect` below a machine.
#[allow(clippy::too_many_arguments)] // Geometry, snapshot facts and look have different owners.
pub(in crate::client::shell) fn paint_project(
    buffer: &mut Buffer,
    hit: Rect,
    rect: Rect,
    endpoint_id: &ClientEndpointId,
    snapshot: &ClientShellSnapshot,
    entry: &WorkspaceEntry,
    look: ProjectLook,
    collapsed_groups: &HashSet<String>,
    config: &ClientShellConfig,
) -> Option<WorkspaceHit> {
    let workspace = snapshot.workspaces.get(entry.index)?;
    let palette = &config.palette;
    let text = text_lines(rect);
    if let Some(color) = look.background(palette) {
        paint_band(buffer, rect, color, palette);
    }

    let (icon, name) = look.place.columns(rect);
    let mut right = text_right(rect);
    let group_toggle = parent_group_key(snapshot, entry.index).map(|key| {
        right = right.saturating_sub(1);
        let marker = if collapsed_groups.contains(&key) {
            "▸"
        } else {
            "▾"
        };
        put_text(
            buffer,
            right,
            rect.y,
            1,
            marker,
            Style::default().fg(palette.accent),
        );
        let toggle = Rect::new(
            right,
            rect.y,
            hit.right().saturating_sub(right),
            rect.height,
        );
        right = right.saturating_sub(1);
        (toggle, key)
    });
    // The group header already shows the shared color. Only a member with a
    // different tag of its own needs a dot.
    if let Some(tag) = look.tag.filter(|tag| look.place.group != Some(*tag)) {
        right = right.saturating_sub(1);
        put_text(
            buffer,
            right,
            rect.y,
            1,
            "●",
            Style::default().fg(tag.color()),
        );
        right = right.saturating_sub(1);
    }

    let spaces = &config.spaces;
    let builtin = spaces.uses_builtin_layout();
    let status = displayed_workspace_status(snapshot, workspace, collapsed_groups);
    let status_style = Style::default().fg(status_color(status, palette));
    let status_mark = status_icon(status, config.status_indicators);
    let places_status = !builtin
        && spaces.rows.iter().flatten().any(|token| {
            matches!(
                token.parts().0,
                crate::config::SpaceSidebarToken::StateIcon
                    | crate::config::SpaceSidebarToken::StateText
            )
        });
    if !places_status
        && matches!(
            status,
            AgentStatus::Working | AgentStatus::Blocked | AgentStatus::Done
        )
    {
        if rect.width >= STATUS_TEXT_COLUMNS {
            let word = status_text(status);
            let width = display_width(word);
            right = right.saturating_sub(width);
            put_text(buffer, right, rect.y, width, word, status_style);
            right = right.saturating_sub(1);
        }
        right = right.saturating_sub(1);
        put_text(buffer, right, rect.y, 1, status_mark, status_style);
        right = right.saturating_sub(1);
    }

    if look.place.child {
        put_text(
            buffer,
            icon.saturating_sub(3),
            rect.y,
            2,
            if entry.last_child { "└─" } else { "├─" },
            Style::default().fg(palette.overlay0),
        );
    }
    put_text(
        buffer,
        icon,
        rect.y,
        right.saturating_sub(icon).min(2),
        if look.expanded { "📂" } else { "📁" },
        Style::default(),
    );
    let room = right.saturating_sub(name);
    let name_style = Style::default()
        .fg(palette.text)
        .add_modifier(Modifier::BOLD);
    let tokens = if builtin {
        Vec::new()
    } else {
        workspace_rows(workspace, status, entry.indented, spaces)
    };
    if tokens.is_empty() {
        put_text(
            buffer,
            name,
            rect.y,
            room,
            &truncate_end(workspace_label(workspace, entry.indented), room.into()),
            name_style,
        );
    }
    for (index, row) in tokens.iter().enumerate().take(text.height.into()) {
        let room = if index == 0 {
            room
        } else {
            text_right(rect).saturating_sub(name)
        };
        let spans = crate::ui::resolved_token_spans(
            row,
            (status_mark, status_style),
            status_style,
            name_style,
            Style::default().fg(if look.focused {
                palette.mauve
            } else {
                palette.overlay0
            }),
            Style::default().fg(palette.overlay1),
            palette,
            room.into(),
        );
        Paragraph::new(Line::from(spans))
            .render(Rect::new(name, rect.y + index as u16, room, 1), buffer);
    }
    if look.stale {
        buffer.set_style(
            text,
            Style::default()
                .fg(palette.overlay0)
                .add_modifier(Modifier::DIM),
        );
    }
    Some(WorkspaceHit {
        rect: hit,
        endpoint_id: endpoint_id.clone(),
        workspace_id: workspace.workspace_id.clone(),
        indented: entry.indented,
        // One column of slack on the left; the name side belongs to the name.
        expander: Rect::new(icon.saturating_sub(1), rect.y, 3, rect.height).intersection(hit),
        group_toggle,
    })
}

/// Collapse key of a parent checkout that has linked worktrees below it.
fn parent_group_key(snapshot: &ClientShellSnapshot, index: usize) -> Option<String> {
    let worktree = snapshot.workspaces.get(index)?.worktree.as_ref()?;
    if worktree.is_linked_worktree {
        return None;
    }
    snapshot
        .workspaces
        .iter()
        .any(|candidate| {
            candidate.worktree.as_ref().is_some_and(|candidate| {
                candidate.key == worktree.key && candidate.is_linked_worktree
            })
        })
        .then(|| worktree.key.clone())
}
