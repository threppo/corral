//! Icon pictures of Corral and Gate items, extracted on one background thread. The Shell can take several
//! milliseconds per icon (more for the first read of a shortcut's icon file), so extracting them while
//! painting froze a Gate halfway through its first unfold (measured 2026-12-22: 156 ms and 236 ms for 60 shortcuts).
//!
//! The UI thread queues [`Job`]s and gets [`WM_ICONS_READY`] when finished icons wait in [`take`]. Only owned
//! pixels cross threads; every Shell object stays on the worker.

use super::shell_items::RasterKey;
use crate::shell::{IconBitmap, ShellItem};
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub(super) const WM_ICONS_READY: u32 = WM_APP + 0x17A;
/// While more icons are queued, finished ones are announced at most this often: each announcement repaints.
const ANNOUNCE_EVERY: Duration = Duration::from_millis(60);

pub(super) struct Job {
    pub key: RasterKey,
    pub item: ShellItem,
    /// The cache generation that asked; an answer for an older one is dropped.
    pub epoch: u64,
}

pub(super) struct Done {
    pub key: RasterKey,
    pub epoch: u64,
    pub bitmap: Option<IconBitmap>,
}

#[derive(Default)]
struct Queue {
    /// Icons being painted now, in paint order.
    urgent: VecDeque<Job>,
    /// Icons fetched ahead of time.
    ahead: VecDeque<Job>,
}

impl Queue {
    fn push(&mut self, job: Job, urgent: bool) {
        self.keep(|key| *key != job.key);
        if urgent { self.urgent.push_back(job) } else { self.ahead.push_back(job) }
    }

    fn pop(&mut self) -> Option<Job> {
        self.urgent.pop_front().or_else(|| self.ahead.pop_front())
    }

    fn keep(&mut self, keep: impl Fn(&RasterKey) -> bool) {
        self.urgent.retain(|job| keep(&job.key));
        self.ahead.retain(|job| keep(&job.key));
    }
}

#[derive(Default)]
struct State {
    jobs: Queue,
    done: Vec<Done>,
    /// An announcement is on its way; cleared when the UI thread takes the results.
    announced: bool,
    window: isize,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| Shared { state: Mutex::new(State::default()), wake: Condvar::new() })
}

fn lock() -> MutexGuard<'static, State> {
    shared().state.lock().unwrap_or_else(|e| e.into_inner())
}

/// Queue `job` and tell `window` when icons are ready. Starts the worker on first use.
pub(super) fn request(window: HWND, job: Job, urgent: bool) {
    static STARTED: OnceLock<bool> = OnceLock::new();
    let started = *STARTED.get_or_init(|| std::thread::Builder::new().name("corral-icons".into()).spawn(work).is_ok());
    let mut state = lock();
    state.window = window.0 as isize;
    if started {
        state.jobs.push(job, urgent);
        drop(state);
        shared().wake.notify_one();
    } else {
        // No worker: answer "no icon" rather than leave the request open for ever.
        state.done.push(Done { key: job.key, epoch: job.epoch, bitmap: None });
        announce(&mut state);
    }
}

/// Drop queued jobs that nothing wants any more.
pub(super) fn keep_jobs(keep: impl Fn(&RasterKey) -> bool) {
    lock().jobs.keep(keep);
}

/// The finished icons. The next one is announced again.
pub(super) fn take() -> Vec<Done> {
    let mut state = lock();
    state.announced = false;
    std::mem::take(&mut state.done)
}

fn announce(state: &mut State) {
    if state.announced || state.done.is_empty() || state.window == 0 { return; }
    state.announced = unsafe { PostMessageW(HWND(state.window as *mut _), WM_ICONS_READY, WPARAM(0), LPARAM(0)) }.is_ok();
}

fn work() {
    // Shell extensions expect an apartment thread; everything they return is released here.
    unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
    let mut last = Instant::now();
    loop {
        let job = {
            let mut state = lock();
            loop {
                if let Some(job) = state.jobs.pop() { break job; }
                announce(&mut state);
                state = shared().wake.wait(state).unwrap_or_else(|e| e.into_inner());
                last = Instant::now();
            }
        };
        let icon = &job.key.icon;
        let bitmap = crate::shell::icon_for_policy(&job.item, icon.size, icon.policy).ok();
        let mut state = lock();
        state.done.push(Done { key: job.key, epoch: job.epoch, bitmap });
        if last.elapsed() >= ANNOUNCE_EVERY {
            announce(&mut state);
            last = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(name: &str, epoch: u64) -> Job {
        let item = ShellItem { parsing_name: name.into(), display_name: name.into(), is_folder: false, is_link: false,
            attributes: 0, modified_unix: None, size: None };
        Job { key: RasterKey::new(name, 96, 32, crate::icon_overlay::Policy(0)), item, epoch }
    }

    #[test]
    fn icons_on_screen_go_first_and_are_queued_once() {
        let mut jobs = Queue::default();
        for name in ["a", "b", "c"] { jobs.push(job(name, 1), false); }
        jobs.push(job("C", 2), true);
        jobs.push(job("d", 2), true);
        jobs.keep(|key| key.icon.name != "b");
        let order: Vec<_> = std::iter::from_fn(|| jobs.pop()).map(|j| (j.key.icon.name, j.epoch)).collect();
        assert_eq!(order, [("c".to_string(), 2), ("d".to_string(), 2), ("a".to_string(), 1)]);
    }
}
