//! Box drawing and block elements, drawn from the cell so tables and frames
//! join at any line height. Fonts size these glyphs for their own line height.
use super::{fill, rect, Cg};
use ghostty_vt::RgbColor;
use objc2_foundation::NSRect;

/// U+2500..=U+257F as octal digits up/right/down/left: 1 light, 2 heavy, 3 double.
#[rustfmt::skip]
const ARMS: [u16; 128] = [
    0o0101, 0o0202, 0o1010, 0o2020, 0o0101, 0o0202, 0o1010, 0o2020,
    0o0101, 0o0202, 0o1010, 0o2020, 0o0110, 0o0210, 0o0120, 0o0220,
    0o0011, 0o0012, 0o0021, 0o0022, 0o1100, 0o1200, 0o2100, 0o2200,
    0o1001, 0o1002, 0o2001, 0o2002, 0o1110, 0o1210, 0o2110, 0o1120,
    0o2120, 0o2210, 0o1220, 0o2220, 0o1011, 0o1012, 0o2011, 0o1021,
    0o2021, 0o2012, 0o1022, 0o2022, 0o0111, 0o0112, 0o0211, 0o0212,
    0o0121, 0o0122, 0o0221, 0o0222, 0o1101, 0o1102, 0o1201, 0o1202,
    0o2101, 0o2102, 0o2201, 0o2202, 0o1111, 0o1112, 0o1211, 0o1212,
    0o2111, 0o1121, 0o2121, 0o2112, 0o2211, 0o1122, 0o1221, 0o2212,
    0o1222, 0o2122, 0o2221, 0o2222, 0o0101, 0o0202, 0o1010, 0o2020,
    0o0303, 0o3030, 0o0310, 0o0130, 0o0330, 0o0013, 0o0031, 0o0033,
    0o1300, 0o3100, 0o3300, 0o1003, 0o3001, 0o3003, 0o1310, 0o3130,
    0o3330, 0o1013, 0o3031, 0o3033, 0o0313, 0o0131, 0o0333, 0o1303,
    0o3101, 0o3303, 0o1313, 0o3131, 0o3333, 0, 0, 0,
    0, 0, 0, 0, 0o0001, 0o1000, 0o0100, 0o0010,
    0o0002, 0o2000, 0o0200, 0o0020, 0o0201, 0o1020, 0o0102, 0o2010,
];
/// Up, right, down, left in AppKit's y-up coordinates.
const DIRS: [(f64, f64); 4] = [(0., 1.), (1., 0.), (0., -1.), (-1., 0.)];
/// Half the distance between the two strokes of a double line.
const GAP: f64 = 1.5;

pub fn is_line(ch: char) -> bool {
    ('\u{2500}'..='\u{257f}').contains(&ch)
}
pub fn is_block(ch: char) -> bool {
    ('\u{2580}'..='\u{259f}').contains(&ch)
}
fn thickness(weight: u16) -> f64 {
    if weight == 2 {
        2.
    } else {
        1.
    }
}
/// Where a stroke of `arm` begins, measured from the cell center towards its edge.
/// `near` is the perpendicular arm on the stroke's own side, `far` the other one.
fn start(arms: [u16; 4], arm: usize, near: usize, far: usize) -> f64 {
    let off = |i: usize| if arms[i] == 3 { GAP } else { 0. };
    let half = |i: usize| thickness(arms[i]) / 2.;
    let through = arms[(arm + 2) % 4] != 0;
    if arms[arm] == 3 {
        return if arms[near] != 0 {
            off(near) - half(near)
        } else if through || arms[far] == 0 {
            0.
        } else {
            -off(far) - half(far)
        };
    }
    let (off, half) = (off(near).max(off(far)), half(near).max(half(far)));
    match (through, arms[near] != 0, arms[far] != 0) {
        (true, ..) | (_, false, false) => 0.,
        (_, true, true) => off - half,
        _ => -off - half,
    }
}
fn arm(c: &Cg, r: NSRect, arms: [u16; 4], i: usize, color: RgbColor) {
    if arms[i] == 0 {
        return;
    }
    let (cx, cy) = center(r);
    let (dx, dy) = DIRS[i];
    let half = thickness(arms[i]) / 2.;
    let (a, b) = ((i + 3) % 4, (i + 1) % 4);
    let strokes: &[(usize, usize, f64)] = if arms[i] == 3 {
        &[(a, b, GAP), (b, a, GAP)]
    } else {
        &[(a, b, 0.)]
    };
    for &(near, far, off) in strokes {
        let s = start(arms, i, near, far);
        let (ox, oy) = (DIRS[near].0 * off, DIRS[near].1 * off);
        let area = if dx != 0. {
            let edge = if dx > 0. {
                r.origin.x + r.size.width
            } else {
                r.origin.x
            };
            let from = cx + dx * s;
            rect(
                from.min(edge),
                cy + oy - half,
                (edge - from).abs(),
                half * 2.,
            )
        } else {
            let edge = if dy > 0. {
                r.origin.y + r.size.height
            } else {
                r.origin.y
            };
            let from = cy + dy * s;
            rect(
                cx + ox - half,
                from.min(edge),
                half * 2.,
                (edge - from).abs(),
            )
        };
        fill(c, area, color);
    }
}
/// One-point strokes around this center land on whole pixels at 1x and 2x.
fn center(r: NSRect) -> (f64, f64) {
    (
        r.origin.x + (r.size.width / 2.).floor() + 0.5,
        r.origin.y + (r.size.height / 2.).floor() + 0.5,
    )
}
fn dashed(c: &Cg, r: NSRect, arms: u16, count: u32, color: RgbColor) {
    let (cx, cy) = center(r);
    let half = thickness(arms & 7 | arms >> 3 & 7) / 2.;
    let across = arms & 0o0101 != 0 || arms & 0o0202 != 0;
    let length = if across { r.size.width } else { r.size.height } / f64::from(count);
    for i in 0..count {
        let at = length * (f64::from(i) + 0.2);
        let area = if across {
            rect(r.origin.x + at, cy - half, length * 0.6, half * 2.)
        } else {
            rect(cx - half, r.origin.y + at, half * 2., length * 0.6)
        };
        fill(c, area, color);
    }
}
fn stroke(c: &Cg, color: RgbColor, path: impl FnOnce()) {
    let components = [
        f64::from(color.r) / 255.,
        f64::from(color.g) / 255.,
        f64::from(color.b) / 255.,
        1.,
    ];
    // grid() installs an RGB stroke space with exactly these four components.
    unsafe { Cg::set_stroke_color(Some(c), components.as_ptr()) };
    Cg::set_line_width(Some(c), 1.);
    Cg::begin_path(Some(c));
    path();
    Cg::stroke_path(Some(c));
}
fn corner(c: &Cg, r: NSRect, right: bool, down: bool, color: RgbColor) {
    let (cx, cy) = center(r);
    let radius = (r.size.width / 2.).floor() - 0.5;
    let (sx, sy) = (if right { 1. } else { -1. }, if down { -1. } else { 1. });
    let edge_x = r.origin.x + if right { r.size.width } else { 0. };
    let edge_y = r.origin.y + if down { 0. } else { r.size.height };
    stroke(c, color, || {
        Cg::move_to_point(Some(c), cx, edge_y);
        Cg::add_line_to_point(Some(c), cx, cy + sy * radius);
        // 0.45 is the usual cubic approximation of a quarter circle.
        Cg::add_curve_to_point(
            Some(c),
            cx,
            cy + sy * radius * 0.45,
            cx + sx * radius * 0.45,
            cy,
            cx + sx * radius,
            cy,
        );
        Cg::add_line_to_point(Some(c), edge_x, cy);
    });
}
fn block(c: &Cg, r: NSRect, ch: char, color: RgbColor, back: RgbColor) {
    let (w, h) = (r.size.width, r.size.height);
    // Fractions of the cell from its lower-left corner.
    let part = |x: f64, y: f64, pw: f64, ph: f64| {
        let area = rect(r.origin.x + w * x, r.origin.y + h * y, w * pw, h * ph);
        fill(c, area, color);
    };
    let n = f64::from(ch as u32 & 0xf);
    match ch {
        '\u{2580}' => part(0., 0.5, 1., 0.5),
        '\u{2581}'..='\u{2588}' => part(0., 0., 1., n / 8.),
        '\u{2589}'..='\u{258f}' => part(0., 0., (16. - n) / 8., 1.),
        '\u{2590}' => part(0.5, 0., 0.5, 1.),
        '\u{2591}'..='\u{2593}' => fill(c, r, super::theme::mix(back, color, n / 4.)),
        '\u{2594}' => part(0., 0.875, 1., 0.125),
        '\u{2595}' => part(0.875, 0., 0.125, 1.),
        _ => {
            // Quadrants as bits: upper left, upper right, lower left, lower right.
            const QUADRANTS: [u8; 10] = [2, 1, 8, 11, 9, 14, 13, 4, 6, 7];
            let bits = QUADRANTS[(ch as usize - 0x2596).min(9)];
            for (bit, x, y) in [(8, 0., 0.5), (4, 0.5, 0.5), (2, 0., 0.), (1, 0.5, 0.)] {
                if bits & bit != 0 {
                    part(x, y, 0.5, 0.5);
                }
            }
        }
    }
}
/// Draws `ch` if it is a box or block element; other characters use the font.
pub fn draw(c: &Cg, r: NSRect, ch: char, color: RgbColor, back: RgbColor) -> bool {
    if is_block(ch) {
        block(c, r, ch, color, back);
        return true;
    }
    if !is_line(ch) {
        return false;
    }
    let arms = ARMS[ch as usize - 0x2500];
    let (left, right) = (r.origin.x, r.origin.x + r.size.width);
    let (bottom, top) = (r.origin.y, r.origin.y + r.size.height);
    let slash = |from: f64, to: f64| {
        stroke(c, color, || {
            Cg::move_to_point(Some(c), left, from);
            Cg::add_line_to_point(Some(c), right, to);
        })
    };
    match ch {
        '\u{2504}'..='\u{2507}' => dashed(c, r, arms, 3, color),
        '\u{2508}'..='\u{250b}' => dashed(c, r, arms, 4, color),
        '\u{254c}'..='\u{254f}' => dashed(c, r, arms, 2, color),
        '\u{256d}' => corner(c, r, true, true, color),
        '\u{256e}' => corner(c, r, false, true, color),
        '\u{256f}' => corner(c, r, false, false, color),
        '\u{2570}' => corner(c, r, true, false, color),
        '\u{2571}' => slash(bottom, top),
        '\u{2572}' => slash(top, bottom),
        '\u{2573}' => {
            slash(bottom, top);
            slash(top, bottom);
        }
        _ => {
            let arms = [arms >> 9 & 7, arms >> 6 & 7, arms >> 3 & 7, arms & 7];
            for i in 0..4 {
                arm(c, r, arms, i, color);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    fn arms(ch: char) -> [u16; 4] {
        let a = ARMS[ch as usize - 0x2500];
        [a >> 9 & 7, a >> 6 & 7, a >> 3 & 7, a & 7]
    }
    #[test]
    fn table_matches_known_characters() {
        for (ch, want) in [
            ('─', [0, 1, 0, 1]),
            ('┃', [2, 0, 2, 0]),
            ('┌', [0, 1, 1, 0]),
            ('┛', [2, 0, 0, 2]),
            ('┼', [1, 1, 1, 1]),
            ('╋', [2, 2, 2, 2]),
            ('╔', [0, 3, 3, 0]),
            ('╝', [3, 0, 0, 3]),
            ('╬', [3, 3, 3, 3]),
            ('╴', [0, 0, 0, 1]),
            ('╿', [2, 0, 1, 0]),
        ] {
            assert_eq!(arms(ch), want, "{ch}");
        }
    }
    #[test]
    fn double_corners_join_outside_and_open_inside() {
        // ╔: the right arm's outer stroke reaches past the outer vertical stroke.
        assert_eq!(start(arms('╔'), 1, 0, 2), -2.);
        assert_eq!(start(arms('╔'), 1, 2, 0), 1.);
        assert_eq!(start(arms('╟'), 1, 0, 2), 1.);
    }
}
