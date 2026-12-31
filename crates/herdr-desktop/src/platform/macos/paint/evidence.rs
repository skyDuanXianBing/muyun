//! Renders synthetic content through the real painter. Run on request:
//! `HERDR_TERM_SHOTS=<dir> cargo test -p herdr-desktop evidence -- --ignored --nocapture`
use super::{theme, Paint, H, W};
use crate::vt::Grid;
use objc2::{rc::Retained, AnyThread};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSDeviceRGBColorSpace, NSGraphicsContext,
};
use objc2_foundation::{NSDictionary, NSSize};

const SAMPLE: &str = include_str!("sample.txt");

fn bitmap(cols: u16, rows: u16) -> (Retained<NSBitmapImageRep>, Retained<NSGraphicsContext>) {
    let (w, h) = (f64::from(cols) * W, f64::from(rows) * H);
    // Null planes ask AppKit to allocate; the format is plain 8-bit RGBA at 2x.
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), (w * 2.) as isize, (h * 2.) as isize,
            8, 4, true, false, NSDeviceRGBColorSpace, 0, 0,
        )
    }
    .expect("bitmap");
    rep.setSize(NSSize::new(w, h));
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep).expect("context");
    (rep, context)
}
fn grid(cols: u16, rows: u16, dark: bool, text: &str) -> Grid {
    let mut g = Grid::new(cols, rows).expect("grid");
    let t = if dark { &theme::DARK } else { &theme::LIGHT };
    g.terminal.write(&t.sequence());
    g.terminal.write(text.replace('\n', "\r\n").as_bytes());
    g.refresh().expect("refresh");
    g
}
#[test]
#[ignore = "writes screenshots"]
fn evidence_images() {
    let dir = std::env::var("HERDR_TERM_SHOTS").expect("HERDR_TERM_SHOTS");
    let (cols, rows) = (108, 38);
    // Escapes are spelled \e in the sample so it stays readable.
    let text = SAMPLE.trim_end().replace("\\e", "\x1b");
    for dark in [false, true] {
        let g = grid(cols, rows, dark, &text);
        let (rep, context) = bitmap(cols, rows);
        let area = super::rect(0., 0., f64::from(cols) * W, f64::from(rows) * H);
        let mut paint = Paint::new();
        let c = context.CGContext();
        paint.grid(&c, area, area, &g, &Default::default());
        let marked = super::rect(24. * W, 0., 400., H);
        paint.preedit(&c, marked, "ni hao 你好");
        context.flushGraphics();
        let png = unsafe {
            rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
        }
        .expect("png");
        let name = if dark { "dark" } else { "light" };
        std::fs::write(format!("{dir}/native-{name}.png"), png.to_vec()).expect("write");
    }
}
/// The window draws one attached terminal, so panes only add styled runs to it.
#[test]
#[ignore = "timing"]
fn evidence_timing() {
    for panes in [1_usize, 15] {
        let (cols, rows) = (150_u16, 45_u16);
        let (across, down) = if panes == 1 { (1, 1) } else { (5, 3) };
        let (w, h) = (usize::from(cols) / across, usize::from(rows) / down);
        let mut text = String::new();
        for y in 0..usize::from(rows) {
            for x in 0..across {
                let i = (y / h * across + x) * 7 + y % h;
                let words = format!("{i:03} 会话输出 path/{i}.rs ok");
                let line: String = words.chars().take(w.saturating_sub(7)).collect();
                let (row, col) = (y + 1, x * w + 1);
                text += &format!(
                    "\x1b[{row};{col}H\x1b[48;2;51;51;51m\x1b[38;2;{};200;120m{line}\x1b[0m│",
                    i * 5 % 256
                );
            }
        }
        let g = grid(cols, rows, false, &text);
        let (_rep, context) = bitmap(cols, rows);
        let area = super::rect(0., 0., f64::from(cols) * W, f64::from(rows) * H);
        let mut paint = Paint::new();
        let c = context.CGContext();
        let mut times: Vec<f64> = (0..220)
            .map(|_| {
                let t = std::time::Instant::now();
                paint.grid(&c, area, area, &g, &Default::default());
                t.elapsed().as_secs_f64() * 1000.
            })
            .skip(20)
            .collect();
        times.sort_by(f64::total_cmp);
        let runs: usize = g.rows.iter().map(Vec::len).sum();
        println!(
            "panes={panes} runs={runs} median={:.2}ms p95={:.2}ms",
            times[100], times[190]
        );
    }
}
