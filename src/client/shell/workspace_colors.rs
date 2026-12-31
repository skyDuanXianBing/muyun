//! Client-local color tags for workspace cards (CF-005).
//!
//! Tags are TUI presentation state: they live in the client chrome preferences,
//! keyed by stable workspace id, and never reach the server or wire protocol.

use std::collections::{BTreeMap, HashMap};

use ratatui::style::Color;

use crate::app::state::Palette;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum WorkspaceColorTag {
    Red,
    Orange,
    Yellow,
    Green,
    Mint,
    Teal,
    Cyan,
    Blue,
    Indigo,
    Purple,
    Pink,
    Brown,
    Gray,
}

/// Longest custom color name; keeps the color menu inside narrow terminals.
const MAX_NAME_CHARS: usize = 24;

impl WorkspaceColorTag {
    pub(super) const ALL: [Self; 13] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Mint,
        Self::Teal,
        Self::Cyan,
        Self::Blue,
        Self::Indigo,
        Self::Purple,
        Self::Pink,
        Self::Brown,
        Self::Gray,
    ];

    pub(super) fn default_label(self) -> &'static str {
        match self {
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Mint => "Mint",
            Self::Teal => "Teal",
            Self::Cyan => "Cyan",
            Self::Blue => "Blue",
            Self::Indigo => "Indigo",
            Self::Purple => "Purple",
            Self::Pink => "Pink",
            Self::Brown => "Brown",
            Self::Gray => "Gray",
        }
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Mint => "mint",
            Self::Teal => "teal",
            Self::Cyan => "cyan",
            Self::Blue => "blue",
            Self::Indigo => "indigo",
            Self::Purple => "purple",
            Self::Pink => "pink",
            Self::Brown => "brown",
            Self::Gray => "gray",
        }
    }

    pub(super) fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tag| tag.key() == value)
    }

    fn rgb(self) -> (u8, u8, u8) {
        // Saturated, macOS-tag-like colors that stay vivid regardless of theme.
        match self {
            Self::Red => (255, 69, 58),
            Self::Orange => (255, 149, 0),
            Self::Yellow => (255, 214, 10),
            Self::Green => (48, 209, 88),
            Self::Mint => (0, 230, 180),
            Self::Teal => (0, 160, 170),
            Self::Cyan => (90, 200, 250),
            Self::Blue => (10, 110, 255),
            Self::Indigo => (94, 92, 230),
            Self::Purple => (191, 90, 242),
            Self::Pink => (255, 55, 150),
            Self::Brown => (172, 128, 84),
            Self::Gray => (142, 142, 147),
        }
    }

    pub(super) fn color(self) -> Color {
        let (r, g, b) = self.rgb();
        Color::Rgb(r, g, b)
    }
}

pub(super) fn order(keys: &[String]) -> Vec<WorkspaceColorTag> {
    let mut tags = vec![];
    for tag in keys.iter().filter_map(|key| WorkspaceColorTag::parse(key)) {
        if !tags.contains(&tag) {
            tags.push(tag)
        }
    }
    tags
}

/// Local presentation only. Do not expose unrelated preferences or let a caller
/// select an arbitrary file or an SSH profile.
pub(crate) fn export_desktop_tags() -> std::io::Result<()> {
    let path = super::preferences::path_for_local_endpoint(
        &crate::server::socket_paths::client_socket_path(),
    );
    let value = desktop_tags(super::preferences::load(&path).unwrap_or_default());
    serde_json::to_writer(std::io::stdout().lock(), &value).map_err(std::io::Error::other)
}
mod edit;
pub(crate) use edit::edit_desktop_tags;
fn desktop_tags(prefs: super::preferences::ClientChromePreferences) -> serde_json::Value {
    let names = names_from_saved(prefs.workspace_color_names);
    let colors = to_saved(&from_saved(prefs.workspace_colors));
    let tags:Vec<_>=WorkspaceColorTag::ALL.into_iter().map(|tag|{
        let (r,g,b)=tag.rgb();
        let name=names.get(&tag).map_or(tag.default_label(),String::as_str);
        serde_json::json!({"id":tag.key(),"name":name,"color":format!("#{r:02x}{g:02x}{b:02x}")})
    }).collect();
    let groups: Vec<_> = order(&prefs.color_group_order)
        .iter()
        .map(|tag| tag.key())
        .collect();
    serde_json::json!({"tags":tags,"colors":colors,"groups":groups})
}

#[test]
fn desktop_tags_are_normalized_and_read_only() {
    let prefs=serde_json::from_value(serde_json::json!({"workspace_color_names":{"red":" 紧急 "},"workspace_colors":{"a":"red","b":"unknown"},"sidebar_width":44})).unwrap();
    let value = desktop_tags(prefs);
    assert_eq!(value["tags"].as_array().unwrap().len(), 13);
    assert_eq!(
        value["tags"][0],
        serde_json::json!({"id":"red","name":"紧急","color":"#ff453a"})
    );
    assert_eq!(value["colors"], serde_json::json!({"a":"red"}));
    assert!(value.get("sidebar_width").is_none());
}

/// Background for the focused card: a light wash of the tag color over the
/// sidebar background, or of the accent color when the card has no tag.
pub(super) fn focused_card_background(tag: Option<WorkspaceColorTag>, palette: &Palette) -> Color {
    // Without a known RGB base (16-color themes) a blend could clash with the
    // terminal background, so keep the theme's own active-row color.
    let Some(base) = [palette.active_row_bg, palette.sidebar_bg, palette.panel_bg]
        .into_iter()
        .find_map(rgb_of)
    else {
        return palette.active_row_bg;
    };
    let (tint, amount) = match tag {
        Some(tag) => (tag.rgb(), 0.28),
        None => match rgb_of(palette.accent) {
            Some(accent) => (accent, 0.22),
            None => return palette.active_row_bg,
        },
    };
    let mix = |base: u8, tint: u8| {
        (f32::from(base) + (f32::from(tint) - f32::from(base)) * amount).round() as u8
    };
    Color::Rgb(
        mix(base.0, tint.0),
        mix(base.1, tint.1),
        mix(base.2, tint.2),
    )
}

fn rgb_of(color: Color) -> Option<(u8, u8, u8)> {
    match color {
        Color::Rgb(r, g, b) => Some((r, g, b)),
        _ => None,
    }
}

/// Unknown or malformed saved values are dropped so one bad entry cannot
/// discard the rest of the client preferences.
pub(super) fn from_saved(saved: BTreeMap<String, String>) -> HashMap<String, WorkspaceColorTag> {
    saved
        .into_iter()
        .filter_map(|(workspace_id, value)| {
            WorkspaceColorTag::parse(&value).map(|tag| (workspace_id, tag))
        })
        .collect()
}

pub(super) fn to_saved(colors: &HashMap<String, WorkspaceColorTag>) -> BTreeMap<String, String> {
    colors
        .iter()
        .map(|(workspace_id, tag)| (workspace_id.clone(), tag.key().to_owned()))
        .collect()
}

pub(super) fn names_from_saved(
    saved: BTreeMap<String, String>,
) -> HashMap<WorkspaceColorTag, String> {
    saved
        .into_iter()
        .filter_map(|(key, name)| {
            let tag = WorkspaceColorTag::parse(&key)?;
            normalize_name(tag, &name).map(|name| (tag, name))
        })
        .collect()
}

pub(super) fn names_to_saved(
    names: &HashMap<WorkspaceColorTag, String>,
) -> BTreeMap<String, String> {
    names
        .iter()
        .map(|(tag, name)| (tag.key().to_owned(), name.clone()))
        .collect()
}

/// Empty names and the built-in name mean "use the default".
fn normalize_name(tag: WorkspaceColorTag, name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty() && name != tag.default_label())
        .then(|| name.chars().take(MAX_NAME_CHARS).collect())
}

impl super::ClientShellState {
    pub(super) fn workspace_color(&self, workspace_id: &str) -> Option<WorkspaceColorTag> {
        self.workspace_colors.get(workspace_id).copied()
    }

    pub(super) fn workspace_color_name(&self, tag: WorkspaceColorTag) -> String {
        self.workspace_color_names
            .get(&tag)
            .cloned()
            .unwrap_or_else(|| tag.default_label().to_owned())
    }

    fn workspace_color_menu_names(&self) -> Vec<String> {
        WorkspaceColorTag::ALL
            .into_iter()
            .map(|tag| self.workspace_color_name(tag))
            .collect()
    }

    pub(super) fn open_workspace_color_names_menu(&mut self, x: u16, y: u16) {
        if !self.active_endpoint_id.is_local() {
            return;
        }
        self.overlay = Some(super::ClientShellOverlay::ContextMenu(
            super::ClientContextMenuOverlay {
                target: super::ClientContextMenuTarget::WorkspaceColorNames {
                    names: self.workspace_color_menu_names(),
                },
                x,
                y,
                highlighted: 0,
            },
        ));
    }

    pub(super) fn open_workspace_color_rename(&mut self, tag: WorkspaceColorTag) {
        if !self.active_endpoint_id.is_local() {
            return;
        }
        self.overlay = Some(super::ClientShellOverlay::Rename(
            super::ClientRenameOverlay {
                title: "rename color (empty restores default)",
                input: super::TextEditor::new(&self.workspace_color_name(tag), false),
                target: super::ClientRenameTarget::ColorName { tag },
            },
        ));
    }

    pub(super) fn set_workspace_color_name(
        &mut self,
        tag: WorkspaceColorTag,
        name: &str,
        outcome: &mut super::ClientShellInput,
    ) {
        if !self.active_endpoint_id.is_local() {
            return;
        }
        if let Some((_, valid)) = &mut self.header_press {
            *valid = false;
        }
        match normalize_name(tag, name) {
            Some(name) => self.workspace_color_names.insert(tag, name),
            None => self.workspace_color_names.remove(&tag),
        };
        self.persist_chrome_preferences(outcome);
        outcome.repaint = true;
    }

    pub(super) fn open_workspace_color_menu(&mut self, workspace_id: String, x: u16, y: u16) {
        if !self.active_endpoint_id.is_local() {
            return;
        }
        let current = self.workspace_color(&workspace_id);
        let highlighted = current
            .and_then(|tag| WorkspaceColorTag::ALL.iter().position(|item| *item == tag))
            .unwrap_or(WorkspaceColorTag::ALL.len());
        self.overlay = Some(super::ClientShellOverlay::ContextMenu(
            super::ClientContextMenuOverlay {
                target: super::ClientContextMenuTarget::WorkspaceColor {
                    workspace_id,
                    current,
                    names: self.workspace_color_menu_names(),
                },
                x,
                y,
                highlighted,
            },
        ));
    }

    pub(super) fn set_workspace_color(
        &mut self,
        workspace_id: String,
        tag: Option<WorkspaceColorTag>,
        outcome: &mut super::ClientShellInput,
    ) {
        if !self.active_endpoint_id.is_local() {
            return;
        }
        let Some(snapshot) = self.snapshot.as_deref() else {
            return;
        };
        if !snapshot
            .workspaces
            .iter()
            .any(|workspace| workspace.workspace_id == workspace_id)
        {
            return;
        }
        // Workspace ids are never reused, so tags of closed workspaces are dead weight.
        self.workspace_colors.retain(|id, _| {
            snapshot
                .workspaces
                .iter()
                .any(|workspace| &workspace.workspace_id == id)
        });
        match tag {
            Some(tag) => self.workspace_colors.insert(workspace_id, tag),
            None => self.workspace_colors.remove(&workspace_id),
        };
        self.retire_color_hits();
        self.persist_chrome_preferences(outcome);
        outcome.repaint = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_tags_roundtrip_and_ignore_unknown_values() {
        let mut saved = BTreeMap::new();
        saved.insert("ws_1".to_owned(), "red".to_owned());
        saved.insert("ws_2".to_owned(), "chartreuse".to_owned());
        let colors = from_saved(saved);
        assert_eq!(colors.len(), 1);
        assert_eq!(colors.get("ws_1"), Some(&WorkspaceColorTag::Red));
        let roundtrip = from_saved(to_saved(&colors));
        assert_eq!(roundtrip, colors);
    }

    #[test]
    fn tags_are_distinct_and_focused_wash_stays_dark() {
        let colors = WorkspaceColorTag::ALL.map(WorkspaceColorTag::rgb);
        for (index, color) in colors.iter().enumerate() {
            assert!(
                !colors[index + 1..].contains(color),
                "duplicate tag color {color:?}"
            );
        }
        let palette = Palette::catppuccin();
        let washed = focused_card_background(Some(WorkspaceColorTag::Red), &palette);
        assert_ne!(washed, palette.active_row_bg);
        let Color::Rgb(r, g, b) = washed else {
            panic!("rgb wash");
        };
        assert!(r > g && r > b && r < 128, "subtle red wash: {washed:?}");
        assert_ne!(
            focused_card_background(None, &palette),
            palette.active_row_bg
        );
        let terminal = Palette::terminal();
        assert_eq!(
            focused_card_background(Some(WorkspaceColorTag::Red), &terminal),
            terminal.active_row_bg
        );
    }

    #[test]
    fn color_names_normalize_and_roundtrip() {
        assert_eq!(normalize_name(WorkspaceColorTag::Red, "  "), None);
        assert_eq!(normalize_name(WorkspaceColorTag::Red, "Red"), None);
        assert_eq!(
            normalize_name(WorkspaceColorTag::Red, " 紧急 ").as_deref(),
            Some("紧急")
        );
        assert_eq!(
            normalize_name(WorkspaceColorTag::Red, &"x".repeat(40)).map(|name| name.len()),
            Some(MAX_NAME_CHARS)
        );
        let mut saved = BTreeMap::new();
        saved.insert("red".to_owned(), "紧急".to_owned());
        saved.insert("chartreuse".to_owned(), "x".to_owned());
        let names = names_from_saved(saved);
        assert_eq!(names.len(), 1);
        assert_eq!(names_from_saved(names_to_saved(&names)), names);
    }
}
