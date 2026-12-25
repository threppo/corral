//! The clock of everything that moves: one message for each picture the screen shows, instead of a window timer
//! (about 64 a second, never in step with the screen, so some pictures stood twice as long as others).
//!
//! A thread waits for the desktop to be composed and posts [`WM_FRAME`]; `window_proc` hands it on as the
//! `WM_TIMER` it replaces. A frame that is still being drawn gets no second message, so a slow one never piles up.

use std::sync::{Condvar, Mutex, Once};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub(crate) const WM_FRAME: u32 = WM_APP + 0x17B;
/// At most about 144 pictures a second, whatever the screen can do.
const SHORTEST: Duration = Duration::from_micros(6_500);

struct Client {
    hwnd: isize,
    id: usize,
    /// Its message is on the way or being handled.
    busy: bool,
}

static CLIENTS: Mutex<Vec<Client>> = Mutex::new(Vec::new());
static WAKE: Condvar = Condvar::new();

fn clients() -> std::sync::MutexGuard<'static, Vec<Client>> { CLIENTS.lock().unwrap_or_else(|e| e.into_inner()) }

/// Sends `hwnd` the timer `id` for every frame until [`stop`]. Starting it again changes nothing.
pub(crate) fn start(hwnd: HWND, id: usize) {
    static THREAD: Once = Once::new();
    THREAD.call_once(|| { let _ = std::thread::Builder::new().name("frames".into()).spawn(run); });
    let mut all = clients();
    if !all.iter().any(|c| (c.hwnd, c.id) == (hwnd.0 as isize, id)) {
        all.push(Client { hwnd: hwnd.0 as isize, id, busy: false });
        WAKE.notify_one();
    }
}

pub(crate) fn stop(hwnd: HWND, id: usize) { clients().retain(|c| (c.hwnd, c.id) != (hwnd.0 as isize, id)) }

/// Whether a [`WM_FRAME`] that arrived is still wanted.
pub(crate) fn wanted(hwnd: HWND, id: usize) -> bool { clients().iter().any(|c| (c.hwnd, c.id) == (hwnd.0 as isize, id)) }

/// The frame was handled; the next one may come.
pub(crate) fn done(hwnd: HWND, id: usize) {
    if let Some(c) = clients().iter_mut().find(|c| (c.hwnd, c.id) == (hwnd.0 as isize, id)) { c.busy = false }
}

fn run() {
    let mut last = Instant::now();
    loop {
        drop(WAKE.wait_while(clients(), |c| c.is_empty()).unwrap_or_else(|e| e.into_inner()));
        // SAFETY: waits for the next composed picture; no arguments.
        if unsafe { DwmFlush() }.is_err() { std::thread::sleep(Duration::from_millis(16)); }
        // Without a screen (locked, remote) the wait returns at once.
        let since = last.elapsed();
        if since < Duration::from_millis(2) { std::thread::sleep(Duration::from_millis(12)); } else if since < SHORTEST { continue }
        last = Instant::now();
        for c in clients().iter_mut().filter(|c| !c.busy) {
            c.busy = unsafe { PostMessageW(HWND(c.hwnd as *mut _), WM_FRAME, WPARAM(c.id), LPARAM(0)) }.is_ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_is_wanted_from_start_to_stop() {
        let (hwnd, id) = (HWND(0x7fff_1234usize as *mut _), 0xBEEF);
        assert!(!wanted(hwnd, id));
        start(hwnd, id);
        start(hwnd, id);
        assert_eq!(clients().iter().filter(|c| c.id == id).count(), 1);
        assert!(wanted(hwnd, id) && !wanted(hwnd, id + 1));
        done(hwnd, id);
        stop(hwnd, id);
        assert!(!wanted(hwnd, id));
    }
}
