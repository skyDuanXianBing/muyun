use super::{text_right, Place};
use crate::client::shell::{
    history::RowView,
    render::{display_width, put_text},
    *,
};
use crate::ui::truncate_end;

/// Source and age give way before a title gets fewer columns than this.
const MIN_TITLE_COLUMNS: u16 = 12;

pub(in crate::client::shell) fn paint_session(
    buffer: &mut Buffer,
    rect: Rect,
    place: Place,
    row: RowView<'_>,
    palette: &Palette,
) {
    let (_, x) = place.columns(rect);
    let right = text_right(rect);
    let room = right.saturating_sub(x);
    let mut line = |text: &str, color| {
        put_text(
            buffer,
            x,
            rect.y,
            room,
            &truncate_end(text, room.into()),
            Style::default().fg(color),
        );
    };
    let (title, provider, source, age) = match row {
        RowView::Session {
            title,
            provider,
            source,
            age,
        } => (title, provider, source, age),
        RowView::Message { text, retry: true } => return line(text, palette.yellow),
        RowView::Message { text, retry: false } => return line(text, palette.subtext0),
        RowView::More => return line("展开更多", palette.subtext0),
        RowView::Candidate(label) => return line(label, palette.accent),
    };
    let wanted = display_width(title).min(MIN_TITLE_COLUMNS);
    let fits = |meta: u16| room >= wanted.saturating_add(meta).saturating_add(2);
    let source_width = display_width(source);
    let age_width = display_width(age);
    let (show_source, show_age) = if fits(source_width + 1 + age_width) {
        (true, true)
    } else {
        (fits(source_width), false)
    };
    let mut end = right;
    if show_age {
        end = end.saturating_sub(age_width);
        put_text(
            buffer,
            end,
            rect.y,
            age_width,
            age,
            Style::default().fg(palette.overlay1),
        );
        end = end.saturating_sub(1);
    }
    if show_source {
        let color = match provider {
            "pi" => palette.mauve,
            "codex" => palette.teal,
            "cc101" => palette.yellow,
            _ => palette.subtext0,
        };
        end = end.saturating_sub(source_width);
        put_text(
            buffer,
            end,
            rect.y,
            source_width,
            source,
            Style::default().fg(color),
        );
        end = end.saturating_sub(2);
    }
    let room = end.saturating_sub(x);
    put_text(
        buffer,
        x,
        rect.y,
        room,
        &truncate_end(title, room.into()),
        Style::default().fg(palette.text),
    );
}
