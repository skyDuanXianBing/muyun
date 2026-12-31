use super::{band::paint_band, text_right, Colors, Header};
use crate::client::shell::{
    render::{display_width, put_text, ShellRenderState},
    workspace_colors::WorkspaceColorTag,
    *,
};
use crate::ui::truncate_end;

#[derive(Clone, PartialEq, Eq)]
pub(in crate::client::shell) struct HeaderHit {
    pub rect: Rect,
    pub tag: WorkspaceColorTag,
    // A color header can only belong to Local; activation or reconnection must
    // nevertheless invalidate a press on the previous presentation.
    pub viewer: ClientEndpointId,
    pub boot: String,
    pub generation: Option<u64>,
    pub revision: u64,
}

impl<'a> ShellRenderState<'a> {
    pub(in crate::client::shell) fn colors_for(
        &self,
        endpoint: &ClientEndpointId,
        config: &ClientShellConfig,
    ) -> Option<Colors<'a>> {
        (!self.sidebar_collapsed
            && config.keybinding_source == ClientShellKeybindingSource::Local
            && endpoint.is_local()
            && (!self.workspace_colors.is_empty() || !self.color_group_order.is_empty()))
        .then_some(Colors {
            order: self.color_group_order,
            tags: self.workspace_colors,
            collapsed: self.collapsed_color_groups,
        })
    }
}

pub(in crate::client::shell) fn paint_header(
    buffer: &mut Buffer,
    rect: Rect,
    header: Header,
    state: &ShellRenderState<'_>,
    config: &ClientShellConfig,
    endpoint: &ClientShellEndpoint,
    hits: &mut ShellHitMap,
) {
    let Some(snapshot) = endpoint.snapshot.as_deref() else {
        return;
    };
    let palette = &config.palette;
    let current =
        &endpoint.endpoint_id == state.active_endpoint_id && header.focused && header.collapsed;
    paint_band(
        buffer,
        rect,
        if palette.surface0 == ratatui::style::Color::Reset {
            palette.surface1
        } else {
            palette.surface0
        },
        palette,
    );
    let arrow = rect.x.saturating_add(2);
    let right = text_right(rect);
    let tag = Style::default().fg(header.tag.color());
    let marker = if header.collapsed { "▸" } else { "▾" };
    for (x, symbol) in [(arrow, marker), (arrow.saturating_add(2), "●")] {
        put_text(buffer, x, rect.y, right.saturating_sub(x), symbol, tag);
    }
    let bold = |color| Style::default().fg(color).add_modifier(Modifier::BOLD);
    let name_x = arrow.saturating_add(4);
    let count = if current {
        format!("◀ {}", header.count)
    } else {
        header.count.to_string()
    };
    let count_x = right
        .saturating_sub(display_width(&count))
        .max(name_x.min(right));
    put_text(
        buffer,
        count_x,
        rect.y,
        right.saturating_sub(count_x),
        &count,
        bold(if current {
            palette.accent
        } else {
            palette.overlay1
        }),
    );
    let name = state
        .workspace_color_names
        .get(&header.tag)
        .map_or(header.tag.default_label(), String::as_str);
    let room = count_x.saturating_sub(1).saturating_sub(name_x);
    put_text(
        buffer,
        name_x,
        rect.y,
        room,
        &truncate_end(name, room.into()),
        bold(if current {
            palette.accent
        } else {
            palette.text
        }),
    );
    if config.mouse_capture && endpoint.status == ClientEndpointStatus::Online {
        hits.color_headers.push(HeaderHit {
            rect,
            tag: header.tag,
            viewer: state.active_endpoint_id.clone(),
            boot: snapshot.boot_id.clone(),
            generation: endpoint.snapshot_generation,
            revision: snapshot.revision,
        });
    }
}

impl ClientShellState {
    pub(in crate::client::shell) fn colors_for_navigation(
        &self,
        endpoint: &ClientEndpointId,
    ) -> Option<Colors<'_>> {
        (endpoint.is_local()
            && self.config.keybinding_source == ClientShellKeybindingSource::Local
            && !self.sidebar_collapsed
            && !self.mobile_layout_active()
            && (!self.workspace_colors.is_empty() || !self.color_group_order.is_empty()))
        .then_some(Colors {
            order: &self.color_group_order,
            tags: &self.workspace_colors,
            collapsed: &self.collapsed_color_groups,
        })
    }
    pub(in crate::client::shell) fn release_color_header(
        &mut self,
        point: (u16, u16),
        outcome: &mut ClientShellInput,
    ) -> bool {
        let Some((pressed, valid)) = self.header_press.take() else {
            return false;
        };
        if valid
            && self.overlay.is_none()
            && pressed.viewer == self.active_endpoint_id
            && self
                .hits
                .color_headers
                .iter()
                .any(|hit| hit == &pressed && contains(hit.rect, point))
            && self.endpoints.iter().any(|ep| {
                ep.endpoint_id.is_local()
                    && ep.status == ClientEndpointStatus::Online
                    && ep.snapshot_generation == pressed.generation
                    && ep.snapshot.as_deref().is_some_and(|s| {
                        s.boot_id == pressed.boot && s.revision == pressed.revision
                    })
            })
        {
            if !self.collapsed_color_groups.remove(&pressed.tag) {
                self.collapsed_color_groups.insert(pressed.tag);
            }
            self.retire_color_hits();
            self.persist_chrome_preferences(outcome);
            outcome.repaint = true;
        }
        true
    }
    pub(in crate::client::shell) fn retire_color_hits(&mut self) {
        if let Some((_, valid)) = &mut self.header_press {
            *valid = false;
        }
        self.workspace_press = None;
        if matches!(self.chrome_drag, Some(ClientChromeDrag::Workspace { .. })) {
            self.chrome_drag = None;
        }
        self.reconcile_history();
        self.hits.color_headers.clear();
        self.hits.workspaces.clear();
        // An Enter must not act on a preview which the user has just hidden.
        if self
            .navigate_workspace_id
            .as_ref()
            .is_some_and(|target| self.color_hides_target(target))
        {
            self.navigate_workspace_id = None;
        }
    }
    pub(in crate::client::shell) fn color_hides_target(
        &self,
        target: &WorkspaceNavigationTarget,
    ) -> bool {
        let Some(colors) = self.colors_for_navigation(&target.endpoint_id) else {
            return false;
        };
        if colors.collapsed.is_empty() {
            return false;
        }
        self.endpoints
            .iter()
            .find(|e| e.endpoint_id == target.endpoint_id)
            .and_then(|e| e.snapshot.as_deref())
            .and_then(|s| super::locate(s, &self.collapsed_groups, colors, &target.workspace_id))
            .is_some_and(|(_, hidden)| hidden)
    }
}
