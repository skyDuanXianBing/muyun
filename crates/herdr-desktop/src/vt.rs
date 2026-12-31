//! One outer grid, independent of how many panes the TUI is presenting.
use crate::pty::Result;
use ghostty_vt::{
    CellColor, CellWide, Dirty, KeyEncoder, RenderCursor, RenderState, RgbColor, RowCells,
    RowIterator, Terminal,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub col: u16,
    pub width: u16,
    pub text: String,
    pub fg: RgbColor,
    pub bg: RgbColor,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
}

pub struct Grid {
    pub terminal: Terminal,
    pub keys: KeyEncoder,
    state: RenderState,
    iter: RowIterator,
    cells: RowCells,
    pub cursor: RenderCursor,
    pub background: RgbColor,
    pub rows: Vec<Vec<Run>>,
}
impl Grid {
    pub fn new(cols: u16, rows: u16) -> Result<Self> {
        let terminal = Terminal::new(cols, rows, 0)?;
        let mut state = RenderState::new()?;
        state.update(&terminal)?;
        Ok(Self {
            cursor: state.cursor()?,
            background: state.colors()?.background,
            terminal,
            state,
            keys: KeyEncoder::new()?,
            iter: RowIterator::new()?,
            cells: RowCells::new()?,
            rows: vec![Vec::new(); rows as usize],
        })
    }
    pub fn resize(&mut self, cols: u16, rows: u16, w: u32, h: u32) -> Result<()> {
        self.terminal.resize(cols, rows, w, h)?;
        self.rows.resize(rows as usize, Vec::new());
        Ok(())
    }
    /// Keep a bounded on-screen explanation if the client prints a version or
    /// connection error before exiting. Never persist or log terminal contents.
    pub fn excerpt(&self) -> Vec<String> {
        let mut out: Vec<_> = self
            .rows
            .iter()
            .rev()
            .filter_map(|row| {
                let mut s = String::new();
                let mut col = 0;
                for run in row {
                    if run.col > col {
                        s.push(' ');
                    }
                    s.push_str(&run.text);
                    col = run.col + run.width;
                }
                let s = s.trim();
                (!s.is_empty()).then(|| s.chars().take(180).collect::<String>())
            })
            .take(5)
            .collect();
        out.reverse();
        out
    }
    pub fn selected(&self, a: (usize, usize), z: (usize, usize)) -> String {
        let (first, last) = (a.min(z), a.max(z));
        let mut lines = vec![];
        for (y, runs) in self.rows.iter().enumerate().take(last.0 + 1).skip(first.0) {
            let start = if y == first.0 { first.1 } else { 0 };
            let end = if y == last.0 { last.1 } else { usize::MAX };
            let mut line = String::new();
            let mut cursor = start;
            for r in runs {
                let x = usize::from(r.col);
                let stop = x + usize::from(r.width);
                if x > end || stop <= start {
                    continue;
                }
                line.extend(std::iter::repeat_n(' ', x.saturating_sub(cursor)));
                if r.text.is_ascii() {
                    line.push_str(
                        &r.text[start.saturating_sub(x).min(r.text.len())
                            ..end.saturating_sub(x).saturating_add(1).min(r.text.len())],
                    );
                } else {
                    line.push_str(&r.text)
                }
                cursor = stop;
            }
            lines.push(line.trim_end().to_owned())
        }
        lines.join("\n")
    }
    pub fn refresh(&mut self) -> Result<Vec<usize>> {
        probe_frame!(span "grid.refresh");
        self.state.update(&self.terminal)?;
        let colors = self.state.colors()?;
        let full = self.state.dirty()? == Dirty::Full || self.background != colors.background;
        self.background = colors.background;
        let prev = self.cursor;
        self.cursor = self.state.cursor()?;
        let rgb = |c, default| match c {
            None => default,
            Some(CellColor::Rgb(c)) => c,
            Some(CellColor::Palette(i)) => colors.palette[i as usize],
        };
        let mut dirty = vec![];
        let mut iter = self.state.populate_row_iterator(&mut self.iter)?;
        for (y, row) in self.rows.iter_mut().enumerate() {
            if !iter.next() {
                break;
            }
            if !full && !iter.dirty()? {
                continue;
            }
            row.clear();
            dirty.push(y);
            let mut cells = iter.populate_cells(&mut self.cells)?;
            let mut col = 0;
            let mut prev_ascii = false;
            while cells.next() {
                let x = col;
                col += 1;
                if cells.is_default_blank()? {
                    prev_ascii = false;
                    continue;
                }
                let d = cells.basic_data()?;
                if matches!(d.wide, CellWide::SpacerHead | CellWide::SpacerTail) {
                    continue;
                }
                let width = if d.wide == CellWide::Wide { 2 } else { 1 };
                let s = d.style;
                let mut fg = rgb(s.fg_color, colors.foreground);
                let mut bg = rgb(s.bg_color.or(cells.content_bg_color()?), colors.background);
                if s.inverse {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if s.invisible {
                    fg = bg;
                }
                if s.faint {
                    fg = RgbColor {
                        r: fg.r.midpoint(bg.r),
                        g: fg.g.midpoint(bg.g),
                        b: fg.b.midpoint(bg.b),
                    };
                }
                let text = cells.grapheme_text()?;
                let ascii = width == 1 && text.len() == 1 && text.is_ascii();
                if let Some(p) = row.last_mut().filter(|p| {
                    prev_ascii
                        && ascii
                        && p.col + p.width == x
                        && (p.fg, p.bg, p.bold, p.italic, p.underline, p.strike)
                            == (fg, bg, s.bold, s.italic, s.underlined, s.strikethrough)
                }) {
                    p.width += 1;
                    p.text.push_str(&text);
                } else {
                    row.push(Run {
                        col: x,
                        width,
                        text,
                        fg,
                        bg,
                        bold: s.bold,
                        italic: s.italic,
                        underline: s.underlined,
                        strike: s.strikethrough,
                    });
                }
                prev_ascii = ascii;
            }
            iter.clear_dirty()?;
        }
        self.state.clean()?;
        if prev != self.cursor {
            for c in [prev, self.cursor] {
                if let Some(v) = c.viewport {
                    if !dirty.contains(&(v.y as usize)) {
                        dirty.push(v.y as usize);
                    }
                }
            }
        }
        Ok(dirty)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grid_preserves_truecolor_and_wide_cell_positions() {
        let mut g = Grid::new(20, 4).unwrap();
        g.terminal.write("\x1b[38;2;20;40;60mAB中Z".as_bytes());
        g.refresh().unwrap();
        let r = &g.rows[0];
        assert_eq!(
            (&*r[0].text, r[0].width, r[0].fg),
            (
                "AB",
                2,
                RgbColor {
                    r: 20,
                    g: 40,
                    b: 60
                }
            )
        );
        assert_eq!((r[1].width, r[2].col), (2, 4));
        assert!(g.refresh().unwrap().is_empty());
        assert_eq!(g.selected((0, 3), (0, 1)), "B中");
    }
}
