//! Defer normal close/quit until pages have flushed pending text. Never
//! sleep on AppKit, and never extend the deadline on repeated requests.
use super::*;
use std::time::{Duration, Instant};
thread_local! {static QUITTING:Cell<bool>=const{Cell::new(false)};}
#[derive(Default)]
pub(super) struct Flush {
    deadline: Cell<Option<Instant>>,
    ready: Cell<bool>,
}
impl Page {
    fn wait_for_page(&self) -> bool {
        let state = self.bridge.ivars();
        if !state.ready.get() || self.flush.ready.get() {
            return false;
        }
        if let Some(deadline) = self.flush.deadline.get() {
            return Instant::now() < deadline;
        }
        let delay = Duration::from_millis(500);
        self.flush.deadline.set(Some(Instant::now() + delay));
        self.bridge.event("app.closing", json!({}));
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            crate::platform::macos::wake();
        });
        true
    }
}

pub(in crate::platform::macos) fn should_close(canvas: &Canvas) -> bool {
    find(canvas).is_none_or(|p| !p.wait_for_page())
}
pub(in crate::platform::macos) fn should_quit() -> NSApplicationTerminateReply {
    if QUITTING.get() {
        return NSApplicationTerminateReply::TerminateLater;
    }
    let mut wait = false;
    for p in pages() {
        wait |= p.wait_for_page();
    }
    if wait {
        QUITTING.set(true);
        // terminate: can itself run on the main dispatch queue. AppKit then
        // runs a nested event loop which cannot re-enter that queue. A run-loop
        // timer must be able to deliver both draft acks and the hard deadline.
        let tick = RcBlock::new(|timer: std::ptr::NonNull<NSTimer>| {
            if QUITTING.get() {
                let all = pages();
                for p in &all {
                    let bridge = &p.bridge;
                    let s = bridge.ivars();
                    while let Some(Delivery::Reply(page, id, result)) = s.service.drafts.poll() {
                        if page == s.service.page.load(Ordering::Acquire) {
                            let pending = s.pending.borrow_mut().remove(&id);
                            if let Some(p) = pending {
                                answer(&p.reply, result);
                            }
                        }
                    }
                }
                poll(&all);
            }
            if !QUITTING.get() {
                // SAFETY: the timer is the current callback argument.
                unsafe { timer.as_ref() }.invalidate();
            }
        });
        // SAFETY: only the AppKit thread schedules and handles this timer.
        unsafe {
            let timer = NSTimer::timerWithTimeInterval_repeats_block(0.01, true, &tick);
            let run = NSRunLoop::mainRunLoop();
            run.addTimer_forMode(&timer, NSRunLoopCommonModes);
            run.addTimer_forMode(&timer, NSModalPanelRunLoopMode);
        }
        NSApplicationTerminateReply::TerminateLater
    } else {
        NSApplicationTerminateReply::TerminateNow
    }
}
pub(in crate::platform::macos::web) fn ready(bridge: &Bridge) {
    if let Some(p) = find(&bridge.ivars().canvas) {
        if p.flush.deadline.get().is_some() {
            p.flush.ready.set(true);
            crate::platform::macos::wake();
        }
    }
}
pub(super) fn poll(all: &[Rc<Page>]) {
    if QUITTING.get() {
        if all.iter().all(|p| !p.wait_for_page()) {
            QUITTING.set(false);
            if let Some(mtm) = MainThreadMarker::new() {
                NSApplication::sharedApplication(mtm).replyToApplicationShouldTerminate(true);
            }
        }
    } else {
        for p in all {
            if p.flush.deadline.get().is_some() && !p.wait_for_page() {
                p.window.performClose(None);
            }
        }
    }
}
