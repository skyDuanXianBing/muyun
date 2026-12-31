//! Interpolate a confirmed one-row translation, not arbitrary application
//! redraws. Never predict text outside the two delivered viewport frames.
use super::{Canvas, Grid, H};
use crate::vt::Run;
use objc2::{DefinedClass, Message};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Motion {
    // Set only by small, precise wheel steps; integer wheels never animate.
    requested: Option<(Instant, f64)>,
    pub(super) edge: Vec<Run>,
    pub(super) offset: f64,
    last: Option<Instant>,
    timer: bool,
}
impl Motion {
    pub(super) fn cancel(&mut self) -> bool {
        self.requested = None;
        self.edge.clear();
        self.last = None;
        std::mem::take(&mut self.offset) != 0.
    }
    pub(super) fn step(&mut self, dy: f64, rows: i32, now: Instant) -> bool {
        if dy == 0.
            || dy.abs() >= H
            || dy * self.offset < 0.
            || self
                .last
                .is_some_and(|t| now.duration_since(t) > Duration::from_millis(38))
        {
            return self.cancel();
        }
        self.last = Some(now);
        if rows != 0 {
            self.requested = Some((now, dy));
            return false;
        }
        if let Some((_, amount)) = self.requested.as_mut() {
            if *amount * dy < 0. {
                return self.cancel();
            }
            *amount += dy;
        }
        if self.offset == 0. {
            return false;
        }
        self.offset = (self.offset.abs() - dy.abs()).max(0.) * self.offset.signum();
        true
    }
    pub(super) fn refresh(&mut self, grid: &mut Grid) -> crate::pty::Result<(Vec<usize>, bool)> {
        let probe = self
            .requested
            .take()
            .filter(|(at, dy)| {
                // The first scroll away from the prompt hides its cursor.
                // Only the new frame needs to be cursor-free; rejecting the
                // old one would stall the second fractional step for a row.
                at.elapsed() < Duration::from_millis(35) && dy.abs() < H && grid.rows.len() >= 4
            })
            .map(|(_, dy)| (dy, grid.rows.clone()));
        let dirty = grid.refresh()?;
        if dirty.is_empty() {
            return Ok((dirty, false));
        }
        let was = self.offset != 0.;
        self.offset = 0.;
        self.edge.clear();
        if let Some((dy, mut old)) = probe {
            let n = old.len() - 1;
            let (previous, next) = if dy > 0. {
                (&old[..n], &grid.rows[1..])
            } else {
                (&old[1..], &grid.rows[..n])
            };
            if !grid.cursor.visible && previous == next && old != grid.rows {
                self.offset = dy.signum() * H - dy;
                self.edge = std::mem::take(&mut old[if dy > 0. { n } else { 0 }]);
            }
        }
        Ok((dirty, was || self.offset != 0.))
    }
}
impl Canvas {
    pub(super) fn settle_scroll(&self) {
        if self.ivars().0.borrow_mut().motion.cancel() {
            self.setNeedsDisplay(true);
        }
    }
    pub(super) fn schedule_settle(&self) {
        use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes, NSTimer};
        let mut state = self.ivars().0.borrow_mut();
        if state.motion.timer || state.motion.offset == 0. {
            return;
        }
        state.motion.timer = true;
        drop(state);
        let canvas = self.retain();
        let tick = block2::RcBlock::new(move |_: std::ptr::NonNull<NSTimer>| {
            let recent = {
                let mut s = canvas.ivars().0.borrow_mut();
                s.motion.timer = false;
                s.motion
                    .last
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(16))
            };
            if recent {
                canvas.schedule_settle()
            } else {
                canvas.settle_scroll()
            }
        });
        // SAFETY: a one-shot main-run-loop block retaining only its own canvas.
        unsafe {
            let timer = NSTimer::timerWithTimeInterval_repeats_block(0.022, false, &tick);
            NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(body: &str) -> Grid {
        let mut g = Grid::new(24, 5).unwrap();
        g.terminal
            .write(format!("\x1b[?25l\x1b[H{body}").as_bytes());
        g.refresh().unwrap();
        g
    }
    #[test]
    fn only_a_matching_one_row_shift_can_interpolate() {
        for (direction, body) in [(1, "0\r\n1\r\n2\r\n3\r\n4"), (-1, "2\r\n3\r\n4\r\n5\r\n6")] {
            let mut g = frame("1\r\n2\r\n3\r\n4\r\n5");
            g.cursor.visible = direction > 0;
            let mut motion = Motion::default();
            let dy = 5. * f64::from(direction);
            g.terminal.write(format!("\x1b[H{body}").as_bytes());
            assert!(!motion.step(dy, direction, Instant::now()));
            assert!(motion.refresh(&mut g).unwrap().1);
            assert_eq!(motion.offset, dy * 3.);
            assert_eq!(motion.edge[0].text, if direction > 0 { "5" } else { "1" });
            for i in (0..3).rev() {
                assert!(motion.step(dy, 0, Instant::now()));
                assert_eq!(motion.offset, dy * f64::from(i));
            }
            assert!(!motion.step(dy, 0, Instant::now()));
        }
    }
    #[test]
    fn application_redraws_cursors_and_opposite_direction_do_not_move_old_rows() {
        for data in [
            "\x1b[H0\r\n1\r\n2\r\n3\r\nx",
            "\x1b[H2\r\n3\r\n4\r\n5\r\n6",
            "\x1b[?25h\x1b[H0\r\n1\r\n2\r\n3\r\n4",
        ] {
            let mut g = frame("1\r\n2\r\n3\r\n4\r\n5");
            g.terminal.write(data.as_bytes());
            let mut motion = Motion::default();
            motion.step(5., 1, Instant::now());
            assert!(!motion.refresh(&mut g).unwrap().1);
            assert_eq!(motion.offset, 0.);
        }
        let mut motion = Motion {
            offset: 15.,
            ..Default::default()
        };
        assert!(motion.step(-2., 0, Instant::now()));
        assert_eq!(motion.offset, 0.);
    }
}
