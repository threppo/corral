//! The windows that show the shadows of the Corrals ([`crate::soft_shadow`]). Each Corral has one: it lets every
//! click through and lies between the loose icons and all Corrals, so a shadow never falls on another Corral.
//!
//! A shadow follows its Corral by the window messages alone (`WM_WINDOWPOSCHANGED`), before the `APP` borrow:
//! whatever moves, hides or closes the Corral's window takes the shadow along.

use super::log;
use crate::geometry::Rect;
use crate::render::{Surface, present_layered};
use crate::soft_shadow::Cast;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

struct Shadow {
    hwnd: HWND,
    /// What it shows now; `None` until the first picture and while the Corral has no shadow.
    cast: Option<Cast>,
    alpha: u8,
}

thread_local! { static SHADOWS: RefCell<HashMap<isize, Shadow>> = RefCell::default(); }

fn key(hwnd: HWND) -> isize { hwnd.0 as isize }

/// The shadow window of `group`, if it has one.
pub(super) fn of(group: HWND) -> Option<HWND> {
    SHADOWS.with(|s| s.borrow().get(&key(group)).map(|s| s.hwnd))
}

pub(super) fn is_shadow(hwnd: HWND) -> bool {
    SHADOWS.with(|s| s.borrow().values().any(|s| s.hwnd == hwnd))
}

/// Gives `group` a (still empty) shadow window next to it.
pub(super) fn attach(group: HWND, create: impl FnOnce(Rect) -> windows::core::Result<HWND>) {
    match create(Rect::new(0, 0, 1, 1)) {
        Ok(hwnd) => {
            unsafe {
                let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) | (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) as isize;
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            SHADOWS.with(|s| s.borrow_mut().insert(key(group), Shadow { hwnd, cast: None, alpha: 0 }));
        }
        Err(e) => log(&format!("shadow window: {e}")),
    }
}

/// Shows `cast` around the Corral window `group`, whose picture was just drawn at `at` (its own coordinates).
pub(super) fn present(group: HWND, cast: Option<Cast>, at: (i32, i32), alpha: u8) {
    let Some((hwnd, same)) = SHADOWS.with(|s| s.borrow().get(&key(group)).map(|s| (s.hwnd, s.cast == cast && s.alpha == alpha))) else { return };
    let cast = cast.filter(|c| c.strength > 0 && alpha > 0);
    let shown = cast.is_some_and(|cast| {
        let m = cast.margin();
        let pos = (at.0 - m, at.1 - m);
        let ok = same || {
            let (w, h) = cast.size();
            Surface::new(w as u32, h as u32).and_then(|mut picture| {
                cast.paint(picture.pixels_mut());
                present_layered(hwnd, &picture, pos, alpha)
            }).is_ok()
        };
        unsafe {
            let _ = SetWindowPos(hwnd, None, pos.0, pos.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | if ok { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW });
        }
        ok
    });
    if !shown { unsafe { let _ = ShowWindow(hwnd, SW_HIDE); } }
    SHADOWS.with(|s| if let Some(s) = s.borrow_mut().get_mut(&key(group)) { (s.cast, s.alpha) = (cast.filter(|_| shown), alpha); });
}

/// `window_proc`, for every window: a Corral that moves, hides, shows or closes.
pub(super) fn follow(hwnd: HWND, msg: u32, lparam: LPARAM) {
    if msg == WM_NCDESTROY {
        if let Some(shadow) = SHADOWS.with(|s| s.borrow_mut().remove(&key(hwnd))) { unsafe { let _ = DestroyWindow(shadow.hwnd); } }
        return;
    }
    if msg != WM_WINDOWPOSCHANGED || lparam.0 == 0 { return }
    let Some((shadow, cast)) = SHADOWS.with(|s| s.borrow().get(&key(hwnd)).map(|s| (s.hwnd, s.cast))) else { return };
    // SAFETY: the message carries a WINDOWPOS for the time of the call.
    let pos = unsafe { &*(lparam.0 as *const WINDOWPOS) };
    let (hide, show) = (pos.flags.contains(SWP_HIDEWINDOW), pos.flags.contains(SWP_SHOWWINDOW));
    let mut flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    let mut at = (0, 0);
    match cast {
        Some(cast) if !pos.flags.contains(SWP_NOMOVE) => at = (pos.x - cast.margin(), pos.y - cast.margin()),
        _ => flags |= SWP_NOMOVE,
    }
    if hide || (show && cast.is_none()) { flags |= SWP_HIDEWINDOW } else if show { flags |= SWP_SHOWWINDOW }
    if hide || show || !flags.contains(SWP_NOMOVE) { unsafe { let _ = SetWindowPos(shadow, None, at.0, at.1, 0, 0, flags); } }
}
