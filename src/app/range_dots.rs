//! Range dots: after a switch a pill shows one dot per Range and the shown Range's name for 1.2 s
//! (ranges-dock-clearview-spec 3.6, named-ranges-spec 3). It sits directly above Corral's desktop layers and
//! below every application, and the window exists only while it shows.

use super::{App, log};
use crate::motion::{self, Curve, Tween};
use crate::render::{Align, RectF, Rgba, Surface, TextStyle, measure_text, present_layered};
use crate::settings_ui::kit::theme::{Theme, Type};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

pub(super) const TIMER_DOTS: usize = 0x5305;
const DOTS_MS: f64 = 1200.0;
/// A sentence takes longer to read than a name.
const SAY_MS: f64 = 2600.0;

const DOT: f32 = 10.0;
const DOT_GAP: f32 = 8.0;
const PAD: f32 = 12.0;
const HEIGHT: f32 = 32.0;
const NAME_GAP: f32 = 12.0;
const NAME_MAX: f32 = 240.0;
const SAY_MAX: f32 = 480.0;
const BOTTOM: f32 = 48.0;

/// Pill geometry in physical pixels.
#[derive(Clone, Debug, PartialEq)]
struct Pill {
    width: i32,
    height: i32,
    /// Left edges of the dots.
    dots: Vec<f32>,
    /// Left edge and width of the name.
    name: Option<(f32, f32)>,
}

/// `count` 0 = only text, a sentence.
fn pill(count: i32, name_width: Option<f32>, scale: f32) -> Pill {
    let count = count.max(0);
    let dots = (0..count).map(|i| (PAD + i as f32 * (DOT + DOT_GAP)) * scale).collect();
    let end = PAD + count as f32 * DOT + (count - 1).max(0) as f32 * DOT_GAP;
    // one spare pixel: a name measured exactly must not be cut by rounding
    let (gap, max) = if count == 0 { (0.0, SAY_MAX) } else { (NAME_GAP, NAME_MAX) };
    let name = name_width.map(|w| ((end + gap) * scale, w.ceil().min(max * scale) + 1.0));
    let right = name.map_or(end * scale, |(left, w)| left + w);
    Pill { width: (right + PAD * scale).ceil() as i32, height: (HEIGHT * scale).round() as i32, dots, name }
}

pub(super) struct Dots {
    hwnd: HWND,
    surface: Surface,
    at: (i32, i32),
    alpha: Tween,
    until: f64,
}

impl Drop for Dots {
    fn drop(&mut self) {
        unsafe { let _ = DestroyWindow(self.hwnd); }
    }
}

unsafe extern "system" fn dots_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn draw(surface: &mut Surface, pill: &Pill, current: i32, name: &str, style: &TextStyle, theme: &Theme, scale: f32) -> windows::core::Result<()> {
    surface.draw(|ctx| {
        ctx.clear(Rgba::TRANSPARENT);
        let (w, h) = (pill.width as f32, pill.height as f32);
        let line = scale.max(1.0);
        ctx.fill_rounded_rect(RectF::new(0.0, 0.0, w, h), h / 2.0, theme.surface)?;
        ctx.stroke_rounded_rect(RectF::new(line / 2.0, line / 2.0, w - line / 2.0, h - line / 2.0), (h - line) / 2.0, line, theme.border)?;
        let d = DOT * scale;
        let top = (h - d) / 2.0;
        for (i, left) in pill.dots.iter().enumerate() {
            let color = if i as i32 == current { theme.accent } else { theme.border_strong };
            ctx.fill_rounded_rect(RectF::new(*left, top, left + d, top + d), d / 2.0, color)?;
        }
        if let Some((left, width)) = pill.name {
            ctx.draw_text(name, RectF::new(left, 0.0, left + width, h), style)?;
        }
        Ok(())
    })
}

impl App {
    /// Show the pill for a switch to Range `current`. Not with one Range: there is nowhere to get lost.
    pub(super) fn dots_show(&mut self, current: i32) {
        let count = self.pages_count();
        if count < 2 || self.settings.disabled || !self.settings.swipe_enabled { self.dots_hide(); return; }
        let name = self.layout.range_name(current).filter(|_| !self.settings.privacy_mode).unwrap_or_default().to_string();
        self.pill_show(count, current, &name, DOTS_MS);
    }

    /// Show a sentence in the same pill.
    pub(super) fn pill_say(&mut self, text: &str) {
        self.pill_show(0, 0, text, SAY_MS);
    }

    fn pill_show(&mut self, count: i32, current: i32, name: &str, stay_ms: f64) {
        // the monitor list has no order: its first entry need not be the main screen
        let primary = self.display_snapshot.as_ref().and_then(|s| s.displays().iter().find(|d| d.primary)).map(|d| (d.work, d.dpi));
        let Some((work, dpi)) = primary.or_else(|| self.monitors.first().map(|m| (m.work, m.dpi))) else { return };
        let scale = dpi as f32 / 96.0;
        let theme = Theme::new(crate::dialog::system_light());
        let style = TextStyle { align: Align::Left, ..Type::BodyStrong.style(dpi, theme.text) };
        let name_width = (!name.is_empty())
            .then(|| measure_text(name, style.family, style.size_px, style.weight).map_or(NAME_MAX * scale, |m| m.0));
        let pill = pill(count, name_width, scale);
        let Ok(mut surface) = Surface::new(pill.width as u32, pill.height as u32) else { return };
        if let Err(e) = draw(&mut surface, &pill, current, name, &style, &theme, scale) {
            log(&format!("range dots: drawing failed: {e}"));
            return;
        }
        let at = (work.left + (work.width() - pill.width) / 2, work.bottom - (BOTTOM * scale) as i32 - pill.height);
        // a quick second switch keeps the pill on screen and only changes what it says
        let shown = self.pages.dots.take();
        let mut alpha = shown.as_ref().map_or(Tween::at_rest(0.0), |d| d.alpha);
        let Some(hwnd) = self.dots_window() else { return };
        let now = motion::now_ms();
        alpha.retarget_scaled(now, 255.0, motion::CLEAR_VIEW_IN_MS, Curve::Out, 255.0, motion::animations_enabled());
        self.pages.dots = Some(Dots { hwnd, surface, at, alpha, until: now + stay_ms });
        self.dots_present(now);
        self.dots_place(hwnd);
        drop(shown);
        unsafe { SetTimer(self.message_window, TIMER_DOTS, motion::FRAME_MS as u32, None); }
    }

    pub(super) fn dots_hide(&mut self) {
        if self.pages.dots.take().is_some() {
            unsafe { let _ = KillTimer(self.message_window, TIMER_DOTS); }
        }
    }

    pub(super) fn dots_visible(&self) -> bool {
        self.pages.dots.is_some()
    }

    fn dots_present(&self, now: f64) {
        if let Some(d) = &self.pages.dots {
            let _ = present_layered(d.hwnd, &d.surface, d.at, d.alpha.value(now).round().clamp(0.0, 255.0) as u8);
        }
    }

    pub(super) fn dots_timer(&mut self) {
        let now = motion::now_ms();
        let window = self.message_window;
        let Some(d) = self.pages.dots.as_mut() else {
            unsafe { let _ = KillTimer(window, TIMER_DOTS); }
            return;
        };
        let leaving = d.alpha.target() == 0.0;
        if !leaving && now >= d.until {
            d.alpha.retarget_scaled(now, 0.0, motion::CLEAR_VIEW_OUT_MS, Curve::Out, 255.0, motion::animations_enabled());
        }
        let done = d.alpha.finished(now);
        let gone = done && d.alpha.target() == 0.0;
        // nothing changes while it stands: sleep until it leaves
        let next = if done && !gone { (d.until - now).max(1.0) } else { motion::FRAME_MS };
        if gone { self.dots_hide(); return; }
        self.dots_present(now);
        unsafe { SetTimer(window, TIMER_DOTS, next.ceil() as u32, None); }
    }

    fn dots_window(&self) -> Option<HWND> {
        static CLASS: AtomicBool = AtomicBool::new(false);
        if !CLASS.swap(true, Ordering::Relaxed) {
            let class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(dots_proc),
                hInstance: self.instance,
                lpszClassName: w!("CorralRangeDots"),
                ..Default::default()
            };
            unsafe { RegisterClassExW(&class) };
        }
        // In the preview the pill belongs to its window. On the desktop it has no owner: raising an owned
        // window would raise the whole desktop surface with it (`zguard`).
        let owner = self.preview_host.unwrap_or_default();
        unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("CorralRangeDots"), w!(""), WS_POPUP, 0, 0, 1, 1, owner, HMENU::default(), self.instance, None,
            )
        }.ok()
    }

    /// Show the window directly above Corral's layers, so applications always cover it.
    fn dots_place(&self, hwnd: HWND) {
        let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW;
        let after = if self.preview_host.is_some() {
            None
        } else if self.peek.is_on() {
            Some(HWND_TOPMOST) // Glance lifts the Corrals above the applications
        } else {
            let Some(base) = self.host.map(|h| h.progman) else { return };
            let mut above = unsafe { GetWindow(base, GW_HWNDPREV) }.unwrap_or_default();
            while !above.0.is_null() && self.is_layer(above) {
                above = unsafe { GetWindow(above, GW_HWNDPREV) }.unwrap_or_default();
            }
            Some(if above.0.is_null() { HWND_TOP } else { above })
        };
        let flags = if after.is_none() { keep | SWP_NOZORDER } else { keep };
        unsafe { let _ = SetWindowPos(hwnd, after.unwrap_or_default(), 0, 0, 0, 0, flags); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pill_without_a_name_is_dots_and_padding() {
        let p = pill(3, None, 1.0);
        assert_eq!(p, Pill { width: 70, height: 32, dots: vec![12.0, 30.0, 48.0], name: None });
        let double = pill(3, None, 2.0);
        assert_eq!((double.width, double.height), (140, 64));
    }

    #[test]
    fn a_name_stands_after_the_dots_and_a_long_one_is_cut() {
        let p = pill(2, Some(50.2), 1.0);
        assert_eq!(p.name, Some((52.0, 52.0)));
        assert_eq!(p.width, 116);
        assert_eq!(pill(2, Some(5000.0), 1.0).name, Some((52.0, NAME_MAX + 1.0)));
    }

    #[test]
    fn a_sentence_has_the_same_room_on_both_sides() {
        let p = pill(0, Some(100.0), 1.0);
        assert_eq!((p.width, p.name, p.dots.len()), (125, Some((12.0, 101.0)), 0));
        assert_eq!(pill(0, Some(5000.0), 1.0).name, Some((12.0, SAY_MAX + 1.0)));
    }

    #[test]
    fn the_current_dot_is_the_only_accent_one() {
        let theme = Theme::new(false);
        let p = pill(3, None, 1.0);
        let mut s = Surface::new(p.width as u32, p.height as u32).unwrap();
        draw(&mut s, &p, 1, "", &Type::BodyStrong.style(96, theme.text), &theme, 1.0).unwrap();
        let pixel = |x: usize| {
            let i = (16 * p.width as usize + x) * 4;
            let b = s.pixels();
            Rgba::new(b[i + 2], b[i + 1], b[i], b[i + 3])
        };
        assert_eq!([pixel(17), pixel(35), pixel(53)], [theme.border_strong, theme.accent, theme.border_strong]);
        assert_eq!(s.pixels()[3], 0, "the corner outside the pill is transparent");
    }
}
