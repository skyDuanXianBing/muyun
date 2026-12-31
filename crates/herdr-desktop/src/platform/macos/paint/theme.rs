//! Terminal colors. Values mirror ui/css/tokens.css; change both together.
//! Everything here affects drawing only, never the terminal's own cells.
use ghostty_vt::RgbColor;

const fn hex(v: u32) -> RgbColor {
    RgbColor {
        r: (v >> 16) as u8,
        g: (v >> 8) as u8,
        b: v as u8,
    }
}
pub struct Theme {
    pub background: RgbColor,
    pub foreground: RgbColor,
    pub muted: RgbColor,
    pub rule: RgbColor,
    /// Replaces neutral blocks painted for the opposite theme.
    pub block: RgbColor,
    pub raised: RgbColor,
    pub accent: RgbColor,
    ansi: [RgbColor; 16],
}
pub static LIGHT: Theme = Theme {
    background: hex(0xfafbfb),
    foreground: hex(0x1a1e1f),
    muted: hex(0x626b6c),
    rule: hex(0xc9d0d0),
    block: hex(0xecf0f0),
    raised: hex(0xffffff),
    accent: hex(0x2f73d8),
    ansi: [
        hex(0x1a1e1f),
        hex(0xb3281f),
        hex(0x1d7440),
        hex(0x8c5000),
        hex(0x1d5cb8),
        hex(0x8a3b9c),
        hex(0x0f6b78),
        hex(0x4b5354),
        hex(0x626b6c),
        hex(0xb3281f),
        hex(0x1d7440),
        hex(0x8c5000),
        hex(0x1d5cb8),
        hex(0x8a3b9c),
        hex(0x0f6b78),
        hex(0x1a1e1f),
    ],
};
pub static DARK: Theme = Theme {
    background: hex(0x131516),
    foreground: hex(0xeaeded),
    muted: hex(0x979fa0),
    rule: hex(0x485051),
    block: hex(0x22282a),
    raised: hex(0x212526),
    accent: hex(0x6ea4f0),
    ansi: [
        hex(0x22282a),
        hex(0xf3938a),
        hex(0x74ca92),
        hex(0xecb761),
        hex(0x86b4f4),
        hex(0xd3a0e2),
        hex(0x7accd6),
        hex(0xbac1c2),
        hex(0x979fa0),
        hex(0xf3938a),
        hex(0x74ca92),
        hex(0xecb761),
        hex(0x86b4f4),
        hex(0xd3a0e2),
        hex(0x7accd6),
        hex(0xeaeded),
    ],
};

fn luminance(c: RgbColor) -> f64 {
    let f = |v: u8| {
        let v = f64::from(v) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
}
pub fn contrast(a: RgbColor, b: RgbColor) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
fn spread(c: RgbColor) -> u8 {
    c.r.max(c.g).max(c.b) - c.r.min(c.g).min(c.b)
}
fn neutral(c: RgbColor) -> bool {
    spread(c) <= 24
}
/// Diff backgrounds can be very pale red or green, so only cool grays get slack.
fn neutral_block(c: RgbColor) -> bool {
    spread(c) <= if c.b >= c.r.max(c.g) { 24 } else { 10 }
}
pub fn mix(a: RgbColor, b: RgbColor, k: f64) -> RgbColor {
    let f = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * k).round() as u8;
    RgbColor {
        r: f(a.r, b.r),
        g: f(a.g, b.g),
        b: f(a.b, b.b),
    }
}

impl Theme {
    pub fn of(background: RgbColor) -> &'static Theme {
        if luminance(background) > 0.18 {
            &LIGHT
        } else {
            &DARK
        }
    }
    fn is_light(&self) -> bool {
        std::ptr::eq(self, &LIGHT)
    }
    /// For the host's own notes over the terminal: ANSI yellow of this theme.
    #[allow(dead_code)] // Used by the same host change as `sequence`.
    pub fn warning(&self) -> RgbColor {
        self.ansi[3]
    }
    /// OSC 10/11/4: default colors and the 16 ANSI colors for `overlay::apply_theme`.
    #[allow(dead_code)] // The host switches to this in its own change; tests already use it.
    pub fn sequence(&self) -> Vec<u8> {
        let rgb = |c: RgbColor| format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b);
        let mut s = format!(
            "\x1b]10;{}\x07\x1b]11;{}\x07",
            rgb(self.foreground),
            rgb(self.background)
        );
        for (i, c) in self.ansi.iter().enumerate() {
            s += &format!("\x1b]4;{i};{}\x07", rgb(*c));
        }
        s.into_bytes()
    }
    /// Colors for one cell style. Programs that assume the opposite theme paint
    /// neutral blocks and text that are unreadable here; those are replaced.
    /// Chromatic backgrounds (diffs, badges) are always kept.
    pub fn adapt(
        &self,
        fg: RgbColor,
        bg: RgbColor,
        page: RgbColor,
        line: bool,
    ) -> (RgbColor, RgbColor) {
        // A headless server resolves SGR 7 before the ANSI blit, replacing default
        // inverse video with this exact truecolor pair. Do not generalize to
        // near-grays or the opposite pair: those are ordinary input backgrounds.
        // Explicit #000 text on #fff is indistinguishable on this transport.
        if fg == hex(0) && bg == hex(0xffffff) {
            return (self.background, self.foreground);
        }
        // Reverse video of the default colors: cursors and selections drawn by programs.
        if fg == page && bg == self.foreground {
            return (fg, bg);
        }
        let l = luminance(bg);
        let opposite = neutral_block(bg) && if self.is_light() { l < 0.16 } else { l > 0.45 };
        let back = if opposite { self.block } else { bg };
        if fg == bg {
            return (back, back); // Concealed text stays concealed.
        }
        let now = contrast(fg, back);
        if line {
            return (if now < 1.5 { self.rule } else { fg }, back);
        }
        if now >= 4.5 {
            return (fg, back);
        }
        if !neutral_block(back) {
            // Only neutral text may change on a colored block.
            let best = [LIGHT.foreground, DARK.foreground]
                .into_iter()
                .max_by(|a, b| contrast(*a, back).total_cmp(&contrast(*b, back)))
                .unwrap_or(fg);
            return (if neutral(fg) { best } else { fg }, back);
        }
        if neutral(fg) {
            // Keep the program's hierarchy: strong text stays strong, dim stays dim.
            let meant = if opposite {
                bg
            } else if self.is_light() {
                DARK.background
            } else {
                LIGHT.background
            };
            let strong = contrast(fg, meant) >= 7. || contrast(self.muted, back) < 4.5;
            return (if strong { self.foreground } else { self.muted }, back);
        }
        if !opposite {
            return (fg, back);
        }
        // Colored text on a replaced block: same hue, just enough contrast.
        let fg = (1..=10)
            .map(|k| mix(fg, self.foreground, f64::from(k) / 10.))
            .find(|c| contrast(*c, back) >= 4.5)
            .unwrap_or(self.foreground);
        (fg, back)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const WHITE: RgbColor = hex(0xffffff);

    #[test]
    fn forwarded_default_inverse_is_distinct_from_input_and_diff_backgrounds() {
        for theme in [&LIGHT, &DARK] {
            let resolve = |fg, bg| theme.adapt(hex(fg), hex(bg), theme.background, false);
            let (ink, fill) = resolve(0, 0xffffff);
            assert_eq!((ink, fill), (theme.background, theme.foreground));
            assert!(contrast(ink, fill) >= 4.5);
            assert_ne!(resolve(0, 0xf0f0f0).1, fill);
            assert_ne!(resolve(0xffffff, 0x373737).1, fill);
            assert_eq!(resolve(0xffffff, 0x1b2f22).1, hex(0x1b2f22));
            assert_eq!(resolve(0xffffff, 0x7a2936).1, hex(0x7a2936));
        }
    }
    #[test]
    fn neutral_blocks_for_the_other_theme_are_replaced_and_readable() {
        for (theme, block, texts) in [
            (&LIGHT, 0x333333, [0xffffff, 0x999999, 0x7fb4ff, 0xffd866]),
            (&LIGHT, 0x373737, [0xeeeeee, 0x808080, 0xff8080, 0x90ee90]),
            (&DARK, 0xf0f0f0, [0x000000, 0x666666, 0x1d5cb8, 0xb3281f]),
        ] {
            for text in texts {
                let (fg, bg) = theme.adapt(hex(text), hex(block), theme.background, false);
                assert_eq!(bg, theme.block);
                assert!(contrast(fg, bg) >= 4.5, "{text:x} on {block:x}");
            }
        }
    }
    #[test]
    fn dim_text_stays_weaker_than_strong_text() {
        let get = |c| {
            LIGHT
                .adapt(hex(c), hex(0x333333), LIGHT.background, false)
                .0
        };
        assert_eq!(get(0xffffff), LIGHT.foreground);
        assert_eq!(get(0x999999), LIGHT.muted);
    }
    #[test]
    fn colors_reverse_video_and_matching_blocks_are_kept() {
        let page = LIGHT.background;
        for (fg, bg) in [
            (WHITE, hex(0x1d5a34)), // Diff backgrounds, strong and pale.
            (WHITE, hex(0x1b2f22)),
            (WHITE, hex(0x371f1e)),
            (hex(0x1a1e1f), hex(0xe6f5ea)), // Light diff background.
            (page, LIGHT.foreground),       // Reverse video.
            (hex(0x1a1e1f), hex(0xf0f0f0)), // Block made for this theme.
            (hex(0xd9822b), page),          // Colored text on the page.
        ] {
            assert_eq!(LIGHT.adapt(fg, bg, page, false), (fg, bg));
        }
        let dark = (DARK.foreground, hex(0xe6f5ea));
        assert_eq!(DARK.adapt(dark.0, dark.1, DARK.background, false).1, dark.1);
        let (fg, bg) = LIGHT.adapt(LIGHT.foreground, hex(0x1d5a34), page, false);
        assert_eq!(bg, hex(0x1d5a34));
        assert!(contrast(fg, bg) >= 4.5);
    }
    #[test]
    fn concealed_text_stays_concealed_and_white_text_appears_on_white() {
        let page = LIGHT.background;
        let (fg, bg) = LIGHT.adapt(hex(0x333333), hex(0x333333), page, false);
        assert_eq!(fg, bg);
        assert_eq!(LIGHT.adapt(page, page, page, false), (page, page));
        assert_eq!(LIGHT.adapt(WHITE, page, page, false).0, LIGHT.foreground);
        assert_eq!(LIGHT.adapt(WHITE, page, page, true).0, LIGHT.rule);
    }
    #[test]
    fn default_palettes_are_readable() {
        for t in [&LIGHT, &DARK] {
            assert!(contrast(t.foreground, t.background) >= 4.5);
            for back in [t.background, t.block] {
                assert!(contrast(t.muted, back) >= 4.5);
            }
            // Color 0 is meant as a background in the dark theme.
            for (i, c) in t.ansi.iter().enumerate().skip(1) {
                assert!(contrast(*c, t.background) >= 4.5, "ansi {i}");
            }
        }
    }
}
