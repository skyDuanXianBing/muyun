//! Item backgrounds. Text sits on the first line of an item, so a plain two-line
//! fill would look bottom-heavy. Half blocks extend the band by half a line on both
//! sides instead, and leave the terminal's own (possibly translucent) background
//! untouched in the other halves.
use crate::client::shell::*;
use ratatui::style::Color;

/// Narrower items are drawn edge to edge.
const MIN_INSET_WIDTH: u16 = 8;

/// The lines of an item above its trailing blank line.
pub(super) fn text_lines(item: Rect) -> Rect {
    let height = item.height.saturating_sub(1).max(1).min(item.height);
    Rect::new(item.x, item.y, item.width, height)
}

/// The part of `item` left for things listed below a machine row.
pub(in crate::client::shell) fn nested(item: Rect) -> Rect {
    let inset = if item.width >= MIN_INSET_WIDTH { 2 } else { 0 };
    Rect::new(item.x + inset, item.y, item.width - inset, item.height)
}

/// Fill the text lines of `item`, half of the blank line below them and half of the
/// line above.
///
/// Items are painted top to bottom, and only sessions come without a blank line of
/// their own. No band follows those directly, so the line above is either empty or
/// already holds the lower half of the previous band.
pub(super) fn paint_band(buffer: &mut Buffer, item: Rect, color: Color, palette: &Palette) {
    let text = text_lines(item);
    if text.is_empty() || color == Color::Reset || color == palette.sidebar_bg {
        return;
    }
    // A compact strip shown while its panes load has no column to spare.
    let inset = u16::from(text.width >= MIN_INSET_WIDTH);
    let columns = text.x.saturating_add(inset)..text.right();
    for x in columns {
        for y in text.y..text.bottom() {
            if let Some(cell) = buffer.cell_mut((x, y)) {
                cell.set_bg(color);
            }
        }
        if let Some(cell) = text.y.checked_sub(1).and_then(|y| buffer.cell_mut((x, y))) {
            if cell.symbol() == "▀" {
                cell.set_bg(color);
            } else {
                cell.set_symbol("▄").set_fg(color);
            }
        }
        if text.bottom() == item.bottom() {
            continue; // Clipped to a single line: the next line is not ours.
        }
        if let Some(cell) = buffer.cell_mut((x, text.bottom())) {
            cell.set_symbol("▀").set_fg(color);
        }
    }
}
