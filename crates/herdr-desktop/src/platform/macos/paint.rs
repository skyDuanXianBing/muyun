use crate::vt::{Grid, Run};
use ghostty_vt::{CursorVisualStyle, RgbColor};
use objc2::{rc::Retained, runtime::AnyObject, AnyThread};
use objc2_app_kit::{
    NSColor, NSFont, NSFontAttributeName, NSFontDescriptorSymbolicTraits,
    NSForegroundColorAttributeName,
};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGContext as Cg;
use objc2_core_text::CTLine;
use objc2_foundation::{NSAttributedString, NSDictionary, NSPoint, NSRect, NSSize, NSString};
use std::collections::HashMap;

mod boxes;
#[cfg(test)]
mod evidence;
pub mod theme;
use theme::Theme;

/// The system monospaced font advances 8.04 pt at 13 pt; whole points keep cell
/// edges on pixels, and `label` absorbs the remaining 0.4%.
pub const W: f64 = 8.;
pub const H: f64 = 20.;
const SIZE: f64 = 13.;
/// Chinese glyphs are one em wide. This size fills two cells without touching.
const WIDE_SIZE: f64 = 15.;
/// Distance from the bottom of a row to the shared baseline.
const BASELINE: f64 = 5.;

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}
pub fn row_rect(bounds: NSRect, y: usize) -> NSRect {
    rect(
        0.,
        bounds.size.height - (y + 1) as f64 * H,
        bounds.size.width,
        H,
    )
}
/// Fills whole device pixels, so neighbouring cells never show a seam at any zoom.
fn fill(c: &Cg, r: NSRect, color: RgbColor) {
    let d = Cg::convert_rect_to_device_space(Some(c), r);
    let edges = |from: f64, length: f64| {
        let start = from.round();
        (start, ((from + length).round() - start).max(1.))
    };
    let (x, w) = edges(d.origin.x, d.size.width);
    let (y, h) = edges(d.origin.y, d.size.height);
    let r = Cg::convert_rect_to_user_space(Some(c), rect(x, y, w, h));
    let components = [
        color.r as f64 / 255.,
        color.g as f64 / 255.,
        color.b as f64 / 255.,
        1.,
    ];
    // grid() installs an RGB fill space; label() saves/restores the CG state.
    unsafe {
        Cg::set_fill_color(Some(c), components.as_ptr());
    }
    Cg::fill_rect(Some(c), r);
}
#[derive(Hash, PartialEq, Eq)]
struct Key(String, [u8; 3], usize);
type Style = ([u8; 3], [u8; 3], bool);
pub struct Paint {
    srgb: Option<CFRetained<objc2_core_graphics::CGColorSpace>>,
    /// Regular, bold, italic, bold italic, then wide regular and wide bold.
    fonts: [Retained<NSFont>; 6],
    lines: HashMap<Key, CFRetained<CTLine>>,
    theme: &'static Theme,
    page: RgbColor,
    colors: HashMap<Style, (RgbColor, RgbColor)>,
}
fn fonts() -> [Retained<NSFont>; 6] {
    // NSFontWeightRegular and NSFontWeightSemibold.
    let (regular, bold) = (0., 0.3);
    let mono = |weight| NSFont::monospacedSystemFontOfSize_weight(SIZE, weight);
    let italic = |weight| {
        let font = mono(weight);
        let slanted = font
            .fontDescriptor()
            .fontDescriptorWithSymbolicTraits(NSFontDescriptorSymbolicTraits::TraitItalic);
        NSFont::fontWithDescriptor_size(&slanted, SIZE).unwrap_or(font)
    };
    let wide = |name: &str, weight| {
        NSFont::fontWithName_size(&NSString::from_str(name), WIDE_SIZE)
            .unwrap_or_else(|| NSFont::systemFontOfSize_weight(WIDE_SIZE, weight))
    };
    [
        mono(regular),
        mono(bold),
        italic(regular),
        italic(bold),
        wide("PingFangSC-Regular", regular),
        wide("PingFangSC-Semibold", bold),
    ]
}
fn advance(line: &CTLine) -> f64 {
    let none = std::ptr::null_mut();
    unsafe { line.typographic_bounds(none, none, none) }
}
impl Paint {
    pub fn new() -> Self {
        Self {
            srgb: objc2_core_graphics::CGColorSpace::with_name(Some(unsafe {
                objc2_core_graphics::kCGColorSpaceSRGB
            })),
            fonts: fonts(),
            lines: HashMap::new(),
            theme: &theme::DARK,
            page: theme::DARK.background,
            colors: HashMap::new(),
        }
    }
    fn line(&mut self, s: &str, fg: RgbColor, font: usize) -> CFRetained<CTLine> {
        if self.lines.len() >= 2048 {
            self.lines.clear();
        }
        let face = &self.fonts[font];
        self.lines
            .entry(Key(s.into(), [fg.r, fg.g, fg.b], font))
            .or_insert_with(|| {
                let color = NSColor::colorWithSRGBRed_green_blue_alpha(
                    fg.r as f64 / 255.,
                    fg.g as f64 / 255.,
                    fg.b as f64 / 255.,
                    1.,
                );
                // These are Apple's immutable attribute keys with matching font/color values.
                unsafe {
                    let attrs = NSDictionary::<NSString, AnyObject>::from_slices(
                        &[NSFontAttributeName, NSForegroundColorAttributeName],
                        &[face, color.as_ref()],
                    );
                    let a = NSAttributedString::initWithString_attributes(
                        NSAttributedString::alloc(),
                        &NSString::from_str(s),
                        Some(&attrs),
                    );
                    CTLine::with_attributed_string((*a).as_ref())
                }
            })
            .clone()
    }
    pub fn label(
        &mut self,
        c: &Cg,
        r: NSRect,
        s: &str,
        fg: RgbColor,
        bold: bool,
        italic: bool,
        grid: bool,
    ) {
        if s.trim().is_empty() {
            return;
        }
        let ascii = s.is_ascii();
        let wide = !ascii && (!grid || r.size.width > W);
        let font = if wide {
            4 + usize::from(bold)
        } else {
            usize::from(bold) + 2 * usize::from(italic)
        };
        let line = self.line(s, fg, font);
        Cg::save_g_state(Some(c));
        let (mut x, mut sx, mut sy) = (0., 1., 1.);
        if grid {
            let natural = advance(&line);
            if ascii && natural > 0. {
                sx = r.size.width / natural;
            } else if natural > r.size.width {
                // A fallback glyph wider than its cells: shrink it, do not cut it.
                sx = r.size.width / natural;
                sy = sx;
            } else {
                x = (r.size.width - natural) / 2.;
            }
        } else {
            Cg::clip_to_rect(Some(c), r);
        }
        Cg::translate_ctm(Some(c), r.origin.x + x, r.origin.y + BASELINE);
        Cg::scale_ctm(Some(c), sx, sy);
        Cg::set_text_position(Some(c), 0., 0.);
        unsafe { line.draw(c) };
        Cg::restore_g_state(Some(c));
    }
    pub fn preedit(&mut self, c: &Cg, r: NSRect, s: &str) {
        let theme = self.theme;
        let font = if s.is_ascii() { 0 } else { 4 };
        let width = advance(&self.line(s, theme.foreground, font)).ceil();
        let area = rect(r.origin.x, r.origin.y, width.min(r.size.width), H);
        fill(c, area, theme.raised);
        self.label(c, area, s, theme.foreground, false, false, false);
        fill(
            c,
            rect(area.origin.x, area.origin.y + 1., area.size.width, 2.),
            theme.accent,
        );
    }
    /// Colors for a run, computed once per distinct style and theme.
    fn colors(&mut self, run: &Run, ch: Option<char>) -> (RgbColor, RgbColor) {
        // Block elements build pictures out of cells; changing one color breaks them.
        if ch.is_some_and(boxes::is_block) {
            return (run.fg, run.bg);
        }
        if self.colors.len() >= 4096 {
            self.colors.clear();
        }
        let (fg, bg) = (run.fg, run.bg);
        let line = ch.is_some_and(boxes::is_line);
        *self
            .colors
            .entry(([fg.r, fg.g, fg.b], [bg.r, bg.g, bg.b], line))
            .or_insert_with(|| self.theme.adapt(fg, bg, self.page, line))
    }
    fn run(&mut self, c: &Cg, y: f64, run: &Run) {
        let r = rect(run.col as f64 * W, y, run.width as f64 * W, H);
        let ch = run.text.chars().next().filter(|c| !c.is_ascii());
        let (fg, bg) = self.colors(run, ch);
        if bg != self.page {
            fill(c, r, bg);
        }
        if !ch.is_some_and(|ch| boxes::draw(c, r, ch, fg, bg)) {
            self.label(c, r, &run.text, fg, run.bold, run.italic, true);
        }
        for (on, up) in [(run.underline, 2.), (run.strike, H / 2.)] {
            if on {
                fill(c, rect(r.origin.x, r.origin.y + up, r.size.width, 1.), fg);
            }
        }
    }
    fn cursor(&mut self, c: &Cg, b: NSRect, g: &Grid) {
        let Some(pos) = g.cursor.viewport.filter(|_| g.cursor.visible) else {
            return;
        };
        let color = self.theme.foreground;
        let y = row_rect(b, pos.y as usize).origin.y;
        let under = g.rows.get(pos.y as usize).and_then(|row| {
            row.iter()
                .find(|r| r.col <= pos.x && pos.x < r.col + r.width)
        });
        let wide = under.is_some_and(|r| r.width == 2 && !r.text.is_ascii());
        let x = if wide {
            under.map_or(pos.x, |r| r.col)
        } else {
            pos.x
        };
        let cell = rect(x as f64 * W, y, if wide { 2. * W } else { W }, H);
        let bar = |x: f64, y: f64, w: f64, h: f64| {
            fill(c, rect(cell.origin.x + x, cell.origin.y + y, w, h), color)
        };
        match g.cursor.visual_style {
            CursorVisualStyle::Bar => bar(0., 1., 2., H - 3.),
            CursorVisualStyle::Underline => bar(0., 1., cell.size.width, 2.),
            CursorVisualStyle::BlockHollow => {
                let (w, h) = (cell.size.width, H - 3.);
                bar(0., 1., w, 1.);
                bar(0., h, w, 1.);
                bar(0., 1., 1., h);
                bar(w - 1., 1., 1., h);
            }
            CursorVisualStyle::Block => {
                bar(0., 1., cell.size.width, H - 3.);
                // The character under the block stays readable in the page color.
                let text = under.and_then(|r| {
                    if r.text.is_ascii() {
                        let i = usize::from(x - r.col);
                        r.text.get(i..i + 1)
                    } else {
                        Some(&*r.text)
                    }
                });
                if let (Some(text), Some(run)) = (text, under) {
                    let page = self.page;
                    self.label(c, cell, text, page, run.bold, run.italic, true);
                }
            }
        }
    }
    pub(super) fn grid(
        &mut self,
        c: &Cg,
        b: NSRect,
        dirty: NSRect,
        g: &Grid,
        motion: &super::scroll::Motion,
    ) {
        if let Some(space) = &self.srgb {
            Cg::set_fill_color_space(Some(c), Some(space));
            Cg::set_stroke_color_space(Some(c), Some(space));
        } else {
            Cg::set_rgb_fill_color(Some(c), 0., 0., 0., 1.);
            Cg::set_rgb_stroke_color(Some(c), 0., 0., 0., 1.);
        }
        if self.page != g.background {
            self.page = g.background;
            self.theme = Theme::of(g.background);
            self.colors.clear();
        }
        fill(c, dirty, g.background);
        for (y, row) in g.rows.iter().enumerate() {
            let mut rr = row_rect(b, y);
            rr.origin.y += motion.offset;
            if rr.origin.y + H <= dirty.origin.y
                || rr.origin.y >= dirty.origin.y + dirty.size.height
            {
                continue;
            }
            probe_frame!(row(y, row));
            for run in row {
                self.run(c, rr.origin.y, run);
            }
        }
        if motion.offset != 0. {
            probe_frame!(motion((motion.offset * 100.) as i32));
            let y = if motion.offset > 0. {
                row_rect(b, g.rows.len()).origin.y
            } else {
                b.size.height
            };
            for run in &motion.edge {
                self.run(c, y + motion.offset, run);
            }
        } else {
            self.cursor(c, b, g);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cell_width_follows_the_font_and_wide_glyphs_fit_two_cells() {
        let mut p = Paint::new();
        let color = theme::LIGHT.foreground;
        for font in 0..4 {
            let step = advance(&p.line("MMMMMMMMMM", color, font)) / 10.;
            assert!((step - W).abs() < 0.1, "font {font}: {step}");
        }
        for font in [4, 5] {
            let width = advance(&p.line("汉", color, font));
            assert!(width <= 2. * W && width > 2. * W - 2., "{width}");
        }
    }
}
