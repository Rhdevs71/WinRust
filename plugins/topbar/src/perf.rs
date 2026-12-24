//! Measurement logging hooks: frame spans for the bar, island and dock
//! paints plus this process's CPU, recorded only while the Settings
//! switch (`perf-log=1` in personal.txt) is on.
//!
//! Off is zero: `span` is one relaxed atomic load and a branch — no
//! clock read, no allocation, no file. On, a span times the paint it
//! wraps on the UI thread and `tick` (the personalisation timer)
//! samples CPU and flushes one window to the capped log and summary
//! in `%LOCALAPPDATA%\WinRust\` (model: `winrust_common::perf`).
//! Switching off flushes the last partial window, then goes silent.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Instant;
use winrust_common::perf::{self as model, Summary, Surface};

static ENABLED: AtomicBool = AtomicBool::new(false);

/// How long a window collects before it is written out.
const FLUSH_MS: u128 = 10_000;

struct Window {
    summary: Summary,
    started: Option<Instant>,
    cpu_prev: Option<(u64, Instant)>,
    /// CPU percent of the last sample, kept for the flush.
    cpu_pct_x10: Option<u32>,
}

thread_local! {
    static WINDOW: RefCell<Window> = const {
        RefCell::new(Window { summary: Summary::EMPTY, started: None, cpu_prev: None, cpu_pct_x10: None })
    };
}

/// The personalisation reload feeds the switch here (mtime-gated, so
/// this costs nothing between settings changes).
pub(crate) fn set_enabled(on: bool) {
    ENABLED.store(on, Relaxed);
}

pub(crate) fn enabled() -> bool {
    ENABLED.load(Relaxed)
}

/// Times one paint of `surface` when logging is on; a no-op guard
/// when off. Hold it for the paint's duration: drop records the span.
pub(crate) fn span(surface: Surface) -> Option<Span> {
    enabled().then(|| Span { surface, start: Instant::now(), armed: true })
}

pub(crate) struct Span {
    surface: Surface,
    start: Instant,
    armed: bool,
}

impl Span {
    /// This tick painted nothing: do not count it as a frame.
    pub(crate) fn discard(mut self) {
        self.armed = false;
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let us = self.start.elapsed().as_micros().min(u64::MAX as u128) as u64;
        WINDOW.with_borrow_mut(|w| {
            if w.started.is_none() {
                w.started = Some(Instant::now());
            }
            w.summary.stats(self.surface).record(us);
        });
    }
}

/// Kernel+user CPU of this process in 100 ns units.
fn process_cpu_100ns() -> Option<u64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut creation: FILETIME = unsafe { std::mem::zeroed() };
    let mut exit: FILETIME = unsafe { std::mem::zeroed() };
    let mut kernel: FILETIME = unsafe { std::mem::zeroed() };
    let mut user: FILETIME = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut creation, &mut exit, &mut kernel, &mut user) };
    if ok == 0 {
        return None;
    }
    let v = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    Some(v(kernel).saturating_add(v(user)))
}

fn cores() -> u32 {
    use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
    let mut info: SYSTEM_INFO = unsafe { std::mem::zeroed() };
    unsafe { GetSystemInfo(&mut info) };
    info.dwNumberOfProcessors.max(1)
}

fn flush(w: &mut Window) {
    let mut summary = std::mem::take(&mut w.summary);
    summary.cpu_pct_x10 = w.cpu_pct_x10.take();
    w.started = None;
    if summary.is_empty() {
        return;
    }
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    model::flush(&summary, ts);
}

/// From the personalisation timer (every few seconds): sample CPU and
/// flush a full window while on; flush the remainder once when the
/// switch has just gone off; otherwise return at the atomic.
pub(crate) fn tick() {
    if !enabled() {
        WINDOW.with_borrow_mut(|w| {
            if w.started.is_some() || !w.summary.is_empty() {
                flush(w);
            }
            w.cpu_prev = None;
        });
        return;
    }
    WINDOW.with_borrow_mut(|w| {
        if w.started.is_none() {
            w.started = Some(Instant::now());
        }
        if let Some(cpu) = process_cpu_100ns() {
            let now = Instant::now();
            if let Some((prev, at)) = w.cpu_prev {
                let wall_ms = now.duration_since(at).as_millis().min(u64::MAX as u128) as u64;
                if let Some(pct) = model::cpu_pct_x10(prev, cpu, wall_ms, cores()) {
                    w.cpu_pct_x10 = Some(pct);
                }
            }
            w.cpu_prev = Some((cpu, now));
        }
        if w.started.is_some_and(|t| t.elapsed().as_millis() >= FLUSH_MS) {
            flush(w);
            w.started = Some(Instant::now());
        }
    });
}
