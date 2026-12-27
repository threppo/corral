//! The top-level "Corral Settings" window: a thin Win32 shell around the off-screen renderer.
//!
//! All painting is `render_settings_state` into a [`Surface`] followed by a `BitBlt`; input is turned
//! into [`Hit`]s by the pure layout code in the parent module. Settings are saved after every change
//! (no Apply button). The window is per-monitor-v2 DPI aware (process setting made in
//! `main`), re-renders at the new DPI on `WM_DPICHANGED`, and has a 760x520 DIP minimum client size.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, EndPaint, GetDC, InvalidateRect, PAINTSTRUCT, ReleaseDC, SRCCOPY,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

use super::backup_dialog::{self, Chosen};
use super::backups;
use super::color_popover;
use super::content::combo_choices;
use super::look_pages::{self, Action as LookAction, ColorChannel, ColorChoice, SliderKind};
use super::rules_dialog::{self, EditOutcome};
use super::rules_page::{self, Action, GroupInfo};
use super::{
    Hit, Page, Theme, View, apply_choice, apply_click, hit_test, nav_width, sc,
};
use crate::color_state::{
    self, ColorEdit, TintMode,
    page::{Caption, ColorPage, Commit, CorralInfo, Ended, Field as ColorField, Scope, Step, Throttle},
};
use crate::render::{RectF, Rgba, Surface};
use crate::settings::{self, Field, Settings};
use crate::snapshot::Action as BackupAction;

const MIN_CLIENT: (f32, f32) = (760.0, 520.0);
const INITIAL_CLIENT: (f32, f32) = (1000.0, 720.0);
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_CLIPCHILDREN.0);
const WM_MOUSELEAVE: u32 = 0x02A3;
const WHEEL_STEP_DIP: f32 = 48.0;
static COLOR_SETTINGS_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// The Corral menu's "Colors..." command, relayed from the WM_COPYDATA handler (colour-state-spec 3.1).
const WM_FOCUS_CORRAL: u32 = WM_APP + 134;
/// Another "Configure Corral..." asked for this window (relayed from the WM_COPYDATA handler).
const WM_RAISE_SELF: u32 = WM_APP + 139;
use settings::style_request::{WM_COLOR_STATUS, status};
const TIMER_LIVE_COLOR: usize = 0xC033;
const TIMER_LOOK: usize = 0xC034;
const TIMER_DESK_SETUP: usize = 0xC035;
/// The clock of the moving pictures (`scenes.rs`), and the shortest time between two of their frames.
const PICTURES: usize = 0xC036;
const PICTURE_FRAME_MS: f64 = 30.0;
/// Nobody has touched the PC for this long: the pictures stand still.
const PICTURES_IDLE_MS: u32 = 60_000;
const LIVE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(16);

struct State {
    settings: Settings,
    /// Last read/successfully saved copy, used to distinguish edits from stale values.
    base: Settings,
    path: PathBuf,
    /// Layout file the Rules page reads Corrals from (read-only).
    layout_path: PathBuf,
    scope_layout: ScopeLayoutCache,
    /// Corrals of the layout (reloaded whenever the Rules page opens).
    groups: Vec<GroupInfo>,
    view: View,
    dpi: u32,
    theme: Theme,
    surface: Option<Surface>,
    caption_visible: bool,
    /// When the moving pictures last moved.
    picture_at: f64,
    look_drag: Option<(SliderKind, i32, i32)>,
    look_dirty: Option<SliderKind>,
    look_last_send: Option<std::time::Instant>,
    look_pending: bool,
    pressed: bool,
    focus_index: Option<usize>,
    focus_visible: bool,
    hover_hit: Hit,
    /// Scope, popover session and stored colour state (colour-state-spec 2.3, 3).
    page: ColorPage,
    /// Bounds the draft frames of the open session to one per 16 ms.
    throttle: Throttle,
    clock: std::time::Instant,
    /// Session whose draft frames the engine currently shows (it needs a cancel when that ends).
    framed: Option<u64>,
    /// The Corral menu asked for this Corral while a popover was open.
    pending_focus: Option<u64>,
    sender: Option<ColorSender>,
    /// Transient engine status that is not an error of the colour page (e.g. the engine is not running).
    notice: String,
    tracking: bool,
    /// Tooltip control of the backup tiles and the text it is currently asked to show.
    tip: HWND,
    tip_text: Vec<u16>,
    /// Previous settings captured before applying a Look preset from Personalization.
    previous_look_settings: Option<Settings>,
}

// One worker owns IPC and disk fallback; the window thread only replaces queued
// previews. A persisted boundary is never overwritten by a subsequent gesture's preview.
struct ColorSender {
    shared: std::sync::Arc<(std::sync::Mutex<SenderQueue>, std::sync::Condvar)>,
    worker: Option<std::thread::JoinHandle<()>>,
}
#[derive(Default)]
struct SenderQueue {
    requests: std::collections::VecDeque<settings::style_request::LiveRequest>,
    closed: bool,
}
impl SenderQueue {
    /// Draft frames of one session replace each other; a commit or cancel is a barrier that
    /// is never overwritten by a later gesture's frames.
    fn submit(&mut self, request: settings::style_request::LiveRequest) {
        if !request.persist && !request.cancel {
            if let Some(last) = self.requests.back_mut().filter(|last| {
                !last.persist && !last.cancel && last.session == request.session && last.target == request.target
            }) {
                let mut patch = last.patch.clone();
                patch.merge(&request.patch);
                *last = settings::style_request::LiveRequest { patch, ..request };
                return;
            }
        }
        self.requests.push_back(request);
    }
}
impl Drop for ColorSender {
    fn drop(&mut self) {
        {
            let (lock, wake) = &*self.shared;
            let mut q = lock.lock().unwrap();
            q.closed = true;
            wake.notify_one();
        }
        // The window is gone: drain final boundaries before this settings process exits.
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl ColorSender {
    fn new(hwnd: HWND, path: PathBuf) -> Self {
        let shared = std::sync::Arc::new((
            std::sync::Mutex::new(SenderQueue::default()),
            std::sync::Condvar::new(),
        ));
        let worker = shared.clone();
        let destination = hwnd.0 as usize;
        let handle = std::thread::spawn(move || {
            use settings::style_request::{Action, LiveOutcome, Request, send_live};
            loop {
                let request = {
                    let (lock, wake) = &*worker;
                    let mut q = lock.lock().unwrap();
                    while q.requests.is_empty() && !q.closed {
                        q = wake.wait(q).unwrap();
                    }
                    let Some(r) = q.requests.pop_front() else {
                        break;
                    };
                    r
                };
                let outcome = send_live(&request);
                let post = |code: usize| unsafe {
                    let _ = PostMessageW(
                        HWND(destination as *mut _),
                        WM_COLOR_STATUS,
                        WPARAM(code),
                        LPARAM(request.session as isize),
                    );
                };
                if !request.persist {
                    // Draft frames and cancels are best effort: with no engine there is no overlay.
                    continue;
                }
                match outcome {
                    LiveOutcome::Applied => post(status::APPLIED),
                    // The engine refused it (target gone, preview instance, queue full): nothing
                    // was stored, the page puts the stored look back.
                    LiveOutcome::Rejected => post(status::ENGINE_SAVE_FAILED),
                    LiveOutcome::PreviewOnly => post(status::PREVIEW_ONLY),
                    LiveOutcome::Unavailable => {
                        // Quiet asynchronous file fallback: engine remains the sole layout writer.
                        // Serialize our own page saves with the worker so neither loses protocol state.
                        let result = write_settings(&path, None, |latest| {
                            let previous = latest
                                .style_request
                                .as_ref()
                                .map(|r| r.nonce)
                                .max(latest.style_result.as_ref().map(|r| r.nonce));
                            let nonce = backups::issue_nonce(previous, backups::now_ms());
                            let mut patch = request.patch.clone();
                            // An unavailable engine has only one file slot. Preserve independent
                            // fields from a queued edit of the same target before replacing it.
                            if let Some(pending) = latest
                                .style_request
                                .as_ref()
                                .filter(|p| p.layout_path == request.layout_path)
                            {
                                let previous_patch = match (&pending.action, request.target) {
                                    (Action::Edit { id, patch }, Some(target)) if *id == target => Some(patch),
                                    (Action::EditAll { patch }, None) => Some(patch),
                                    _ => None,
                                };
                                if let Some(previous_patch) = previous_patch {
                                    let mut merged = previous_patch.clone();
                                    merged.merge(&patch);
                                    patch = merged;
                                }
                            }
                            latest.style_request = Some(Request {
                                nonce,
                                layout_path: request.layout_path.clone(),
                                action: match request.target {
                                    Some(id) => Action::Edit { id, patch },
                                    None => Action::EditAll { patch },
                                },
                            });
                            latest.style_result = None;
                            Ok(())
                        });
                        post(if result.is_ok() {
                            status::QUEUED_IN_FILE
                        } else {
                            status::FILE_SAVE_FAILED
                        });
                    }
                }
            }
        });
        Self {
            shared,
            worker: Some(handle),
        }
    }
    fn submit(&self, request: settings::style_request::LiveRequest) {
        let (lock, wake) = &*self.shared;
        let mut q = lock.lock().unwrap();
        q.submit(request);
        wake.notify_one();
    }
}

fn read_dword(subkey: windows::core::PCWSTR, name: windows::core::PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4u32;
    // SAFETY: `value` / `size` describe a DWORD buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    status.is_ok().then_some(value)
}

/// Corral amber is fixed; Windows controls only the light/dark selection.
fn system_theme() -> Theme {
    let light = read_dword(
        w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
        w!("AppsUseLightTheme"),
    ) == Some(1);
    if light { Theme::light() } else { Theme::dark() }
}

fn caption_theme(hwnd: HWND, theme: &Theme) {
    use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
    let colorref = |c: Rgba| u32::from(c.r) | (u32::from(c.g) << 8) | (u32::from(c.b) << 16);
    let dark = i32::from(!theme.light);
    let background = colorref(theme.panel_bg);
    let foreground = colorref(theme.header_text);
    // Unsupported attributes fail harmlessly on Windows versions before 11.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(20),
            (&dark as *const i32).cast(),
            4,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(35),
            (&background as *const u32).cast(),
            4,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(36),
            (&foreground as *const u32).cast(),
            4,
        );
    }
}

/// Pure work-area policy, including the non-client frame. Small work areas win over minimums.
fn opening_bounds(work: (i32, i32, i32, i32), desired: (i32, i32)) -> (i32, i32, i32, i32) {
    let (left, top, right, bottom) = work;
    let width = (right - left).max(1);
    let height = (bottom - top).max(1);
    let (w, h) = if desired.0 > width || desired.1 > height {
        (
            desired.0.min((width as f32 * 0.9).floor() as i32),
            desired.1.min((height as f32 * 0.9).floor() as i32),
        )
    } else {
        desired
    };
    (
        left + (width - w) / 2,
        top + (height - h) / 2,
        w.max(1),
        h.max(1),
    )
}

fn monitor_work(hwnd: HWND) -> RECT {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
    }
    info.rcWork
}

fn outer_size(client: (f32, f32), dpi: u32) -> (i32, i32) {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: sc(client.0, dpi),
        bottom: sc(client.1, dpi),
    };
    // SAFETY: plain geometry call on a local RECT.
    let _ = unsafe { AdjustWindowRectExForDpi(&mut r, STYLE, false, WINDOW_EX_STYLE(0), dpi) };
    (r.right - r.left, r.bottom - r.top)
}

fn state_ptr(hwnd: HWND) -> *mut State {
    // SAFETY: reads the pointer stored by WM_NCCREATE (null before / after).
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State }
}

fn client_size(hwnd: HWND) -> (i32, i32) {
    let mut r = RECT::default();
    // SAFETY: valid window and out pointer.
    let _ = unsafe { GetClientRect(hwnd, &mut r) };
    (r.right - r.left, r.bottom - r.top)
}

fn point_of(l: LPARAM) -> (i32, i32) {
    (
        (l.0 & 0xFFFF) as i16 as i32,
        ((l.0 >> 16) & 0xFFFF) as i16 as i32,
    )
}

fn invalidate(hwnd: HWND) {
    // Covers page/scroll/reflow, settings/gates, scope/backups/rules, focus reveal,
    // captions/status and theme/DPI changes, including partial slider repaints.
    super::uia::invalidate(hwnd);
    repaint(hwnd);
}

/// Hover/pressed visuals and asynchronous preview frames do not change UIA metadata.
fn repaint(hwnd: HWND) {
    // SAFETY: valid window; whole client.
    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

fn key_down(key: i32) -> bool {
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(key) < 0 }
}
fn keyboard_page(hwnd: HWND, page: Page) {
    let dpi = state_mut(hwnd).map(|s| s.dpi).unwrap_or(96);
    let (_, height) = client_size(hwnd);
    let (x, y, w, h) = super::nav_item_rect(page.index(), dpi, height);
    // Use the existing navigation action so enter/leave and backing data remain identical.
    on_click(hwnd, (x + w / 2, y + h / 2));
}

/// Only Alt+Down belongs to settings among system keys; leave Alt+F4/Space to Windows.
fn dispatch_settings_key(message: u32, key: usize, alt: bool) -> bool {
    message == WM_KEYDOWN || (message == WM_SYSKEYDOWN && alt && key == 0x28)
}

/// Alt+Down opens dropdowns only; it must not become ordinary Down on another control.
fn focused_key_allowed(hit: Hit, key: usize, alt: bool) -> bool {
    !alt || key != 0x28 || matches!(hit, Hit::Combo { .. } | Hit::ColorTarget { .. } | Hit::RuleAction(_))
}

/// Production focus reveal, with content-space bounds and a special case for page masters.
fn focused_scroll(
    page: Page,
    hit: Hit,
    rect: RectF,
    dpi: u32,
    height: i32,
    scroll: i32,
    max_scroll: i32,
) -> i32 {
    if matches!(hit, Hit::Nav(_)) {
        return scroll;
    }
    let scale = dpi as f32 / 96.0;
    let master = super::content::content(page)
        .master
        .is_some_and(|f| hit == Hit::Toggle(f));
    let world = RectF::new(
        rect.left / scale,
        (rect.top + scroll as f32) / scale,
        rect.right / scale,
        (rect.bottom + scroll as f32) / scale,
    );
    (super::kit::layout::reveal_focus(
        scroll as f32 / scale,
        world,
        height as f32 / scale,
        max_scroll as f32 / scale,
        master,
    ) * scale)
        .round() as i32
}

fn keyboard(hwnd: HWND, key: usize) -> bool {
    let reverse = key_down(0x10);
    if key == 9 && key_down(0x11) {
        let page = state_mut(hwnd)
            .map(|s| s.view.page)
            .unwrap_or(Page::Welcome);
        let index = Page::ALL.iter().position(|p| *p == page).unwrap_or(0);
        let n = Page::ALL.len();
        keyboard_page(
            hwnd,
            Page::ALL[(index + n + if reverse { n - 1 } else { 1 }) % n],
        );
        if let Some(st) = state_mut(hwnd) {
            st.focus_index = Some(0);
            st.focus_visible = true;
        }
        focus_refresh(hwnd);
        return true;
    }
    let Some(st) = state_mut(hwnd) else {
        return false;
    };
    let (w, h) = client_size(hwnd);
    let targets = super::focus_targets_with(
        &display_settings(st),
        &st.groups,
        st.view.page,
        st.dpi,
        w,
        h,
        st.view.scroll,
    )
    .unwrap_or_default();
    if targets.is_empty() {
        return false;
    }
    if key == 9 {
        let mut focus = super::kit::focus::FocusModel {
            focused: st.focus_index,
            keyboard_visible: st.focus_visible,
        };
        st.focus_index = focus.advance(&vec![true; targets.len()], reverse);
        st.focus_visible = focus.keyboard_visible;
        focus_refresh(hwnd);
        return true;
    }
    // Mouse focus remains active even while its keyboard-only ring is hidden.
    let Some(current) = super::kit::focus::active_index(st.focus_index, targets.len()) else {
        return false;
    };
    let (hit, r) = targets[current];
    if !focused_key_allowed(hit, key, key_down(0x12)) {
        return false;
    }
    if let Hit::LookAction(action) = hit {
        if let LookAction::Slider { kind, .. } = action {
            if matches!(key, 0x20 | 0x0d) {
                return true;
            }
            if matches!(key,0x25..=0x28|0x21..=0x24) {
                let old = look_slider_value(st, kind);
                let max = if kind == SliderKind::Blur { 4 } else { 100 };
                let step = if kind == SliderKind::Blur { 1 } else { 10 };
                let value = match key {
                    0x24 => 0,
                    0x23 => max,
                    0x21 => old + step,
                    0x22 => old - step,
                    0x25 | 0x28 => old - 1,
                    _ => old + 1,
                };
                st.focus_visible = true;
                set_look_slider(hwnd, kind, value, true);
                focus_refresh(hwnd);
                return true;
            }
        }
        if let LookAction::Color { channel, .. } = action {
            if matches!(key, 0x25 | 0x27) {
                let next = if key == 0x25 {
                    current.saturating_sub(1)
                } else {
                    (current + 1).min(targets.len() - 1)
                };
                if matches!(targets[next].0,Hit::LookAction(LookAction::Color{channel:c,..}) if c==channel)
                {
                    st.focus_index = Some(next);
                    st.focus_visible = true;
                    focus_refresh(hwnd);
                }
                return true;
            }
        }
        if matches!(key, 0x25 | 0x27) {
            let delta = if key == 0x25 { -1 } else { 1 };
            let next = match action {
                LookAction::CamouflageMode(_) => Some(LookAction::CamouflageMode((look_pages::camouflage_mode() + delta).clamp(0, 2))),
                LookAction::TintMode(_) => Some(LookAction::TintMode(
                    (look_pages::tint_mode(&st.page.effective()) + delta).clamp(0, 2),
                )),
                LookAction::Style(super::style_menus::Cmd::Darken(_)) => {
                    Some(LookAction::Style(super::style_menus::Cmd::Darken(
                        (st.settings.darken_titlebars as i64 + delta).clamp(0, 2) as u32,
                    )))
                }
                _ => None,
            };
            if let Some(next) = next {
                st.focus_visible = true;
                look_action(hwnd, next, (r.left as i32, r.bottom as i32));
                focus_refresh(hwnd);
                return true;
            }
        }
        if matches!(key, 0x20 | 0x0d) {
            look_action(
                hwnd,
                action,
                ((r.left + r.right) as i32 / 2, (r.top + r.bottom) as i32 / 2),
            );
            focus_refresh(hwnd);
            return true;
        }
    }
    if let Hit::ColorTarget { anchor } = hit {
        if key == 0x28 && key_down(0x12) {
            select_color_target(hwnd, anchor);
            return true;
        }
    }
    if let Hit::RuleAction(action) = hit {
        if matches!(action, Action::DefaultDest { .. })
            && matches!(key, 0x26 | 0x28)
            && !key_down(0x12)
        {
            use crate::round_up::Destination;
            let options: Vec<Destination> = std::iter::once(Destination::Desktop)
                .chain(
                    rules_page::pickable(&st.groups)
                        .iter()
                        .map(|g| Destination::Corral { id: g.id as u64 }),
                )
                .collect();
            let index = options
                .iter()
                .position(|v| *v == st.settings.round_up.default_destination)
                .unwrap_or(0);
            let next = if key == 0x26 {
                index.saturating_sub(1)
            } else {
                (index + 1).min(options.len() - 1)
            };
            st.settings.round_up.default_destination = options[next].clone();
            st.focus_visible = true;
            save(st);
            invalidate(hwnd);
            return true;
        }
        // Alt+Up / Alt+Down move the focused rule (round-up-spec 5).
        if key_down(0x12) && matches!(key, 0x26 | 0x28) {
            if let Action::ToggleRule(i) | Action::EditRule(i) | Action::RuleDest { index: i, .. } = action {
                let up = key == 0x26;
                let moved = if up { i.checked_sub(1) } else { Some(i + 1) };
                let last = st.settings.round_up.rules.len();
                if let Some(to) = moved.filter(|to| *to < last) {
                    rules_action(hwnd, Action::MoveRule { index: i, up });
                    // Keep the focus on the same rule at its new place.
                    if let Some(st) = state_mut(hwnd) {
                        let (w, h) = client_size(hwnd);
                        let again = super::focus_targets_with(
                            &display_settings(st),
                            &st.groups,
                            st.view.page,
                            st.dpi,
                            w,
                            h,
                            st.view.scroll,
                        )
                        .unwrap_or_default();
                        let same_kind = |hit: &Hit| match (action, hit) {
                            (Action::ToggleRule(_), Hit::RuleAction(Action::ToggleRule(n))) => *n == to,
                            (Action::EditRule(_), Hit::RuleAction(Action::EditRule(n))) => *n == to,
                            (Action::RuleDest { .. }, Hit::RuleAction(Action::RuleDest { index: n, .. })) => *n == to,
                            _ => false,
                        };
                        if let Some(at) = again.iter().position(|(hit, _)| same_kind(hit)) {
                            st.focus_index = Some(at);
                            st.focus_visible = true;
                        }
                    }
                    focus_refresh(hwnd);
                }
                return true;
            }
        }
        if key == 0x79 && reverse {
            let context = match action {
                Action::ToggleRule(i) | Action::EditRule(i) | Action::RuleDest { index: i, .. } => {
                    Some(i)
                }
                _ => None,
            };
            if let Some(index) = context {
                rules_action(
                    hwnd,
                    Action::RuleContext {
                        index,
                        anchor: (r.left as i32, r.bottom as i32),
                    },
                );
                return true;
            }
        }
        if matches!(key, 0x20 | 0x0d)
            || (key == 0x28
                && key_down(0x12)
                && matches!(action, Action::DefaultDest { .. } | Action::RuleDest { .. }))
        {
            st.focus_visible = true;
            rules_action(hwnd, action);
            focus_refresh(hwnd);
            return true;
        }
    }
    if !focused_key_allowed(hit, key, key_down(0x12)) {
        return false;
    }
    if matches!(key, 0x20 | 0x0d | 0x21..=0x28) {
        st.focus_visible = true;
    }
    if matches!(hit, Hit::Nav(_)) && matches!(key, 0x26 | 0x28 | 0x24 | 0x23) {
        let index = Page::ALL
            .iter()
            .position(|p| *p == st.view.page)
            .unwrap_or(0);
        let n = Page::ALL.len();
        let next = match key {
            0x24 => 0,
            0x23 => n - 1,
            0x26 => (index + n - 1) % n,
            _ => (index + 1) % n,
        };
        keyboard_page(hwnd, Page::ALL[next]);
        focus_refresh(hwnd);
        return true;
    }
    if hit == Hit::Spacing && matches!(key, 0x26 | 0x28 | 0x21 | 0x22 | 0x24 | 0x23) {
        let value = st.settings.snap_padding as i32;
        let desired = match key {
            0x24 => 0,
            0x23 => 100,
            0x26 => value + 1,
            0x28 => value - 1,
            0x21 => value + 10,
            _ => value - 10,
        };
        super::adjust_spacing(&mut st.settings, desired - value);
        save(st);
        invalidate(hwnd);
        return true;
    }
    if super::desktop_pages::same_choice(hit, hit) {
        if matches!(key, 0x25..=0x28) {
            let group: Vec<_> = targets
                .iter()
                .enumerate()
                .filter(|(_, (h, _))| super::desktop_pages::same_choice(*h, hit))
                .collect();
            if let Some(position) = group.iter().position(|(i, _)| *i == current) {
                let next = super::desktop_pages::radio_step(key, position, group.len());
                let (index, (_, rect)) = group[next];
                st.focus_index = Some(index);
                on_click(
                    hwnd,
                    (
                        ((rect.left + rect.right) / 2.0) as i32,
                        ((rect.top + rect.bottom) / 2.0) as i32,
                    ),
                );
                focus_refresh(hwnd);
                return true;
            }
        }
    }
    if let Hit::Combo { field, .. } = hit {
        if matches!(key, 0x26 | 0x28) && !key_down(0x12) {
            let choices = combo_choices(field, super::content::choice_value(&st.settings, field));
            if !choices.is_empty() {
                let index = choices
                    .iter()
                    .position(|(_, v)| *v == super::content::choice_value(&st.settings, field))
                    .unwrap_or(0);
                let next = if key == 0x26 {
                    index.saturating_sub(1)
                } else {
                    (index + 1).min(choices.len() - 1)
                };
                let value = choices[next].1;
                if field == Field::BlendIconOpacity {
                    apply_camouflage(st, super::camouflage_options::Change::Field(field, value));
                } else {
                    apply_choice(&mut st.settings, field, value);
                    save(st);
                }
                invalidate(hwnd);
            }
            return true;
        }
    }
    if matches!(key, 0x20 | 0x0d)
        || (key == 0x28 && key_down(0x12) && matches!(hit, Hit::Combo { .. }))
    {
        on_click(
            hwnd,
            (
                ((r.left + r.right) / 2.0) as i32,
                ((r.top + r.bottom) / 2.0) as i32,
            ),
        );
        focus_refresh(hwnd);
        return true;
    }
    false
}
fn focus_refresh(hwnd: HWND) {
    let Some(st) = state_mut(hwnd) else { return };
    let (w, h) = client_size(hwnd);
    let mut targets = super::focus_targets_with(
        &display_settings(st),
        &st.groups,
        st.view.page,
        st.dpi,
        w,
        h,
        st.view.scroll,
    )
    .unwrap_or_default();
    if let Some(index) = st.focus_index.filter(|i| *i < targets.len()) {
        let (hit, r) = targets[index];
        if !matches!(hit, Hit::Nav(_)) {
            let max = page_max_scroll(st, w, h);
            let viewport = h - super::caption_bottom_padding(st.dpi, status_caption(st).is_some());
            st.view.scroll = focused_scroll(st.view.page, hit, r, st.dpi, viewport, st.view.scroll, max);
            clamp_scroll(st, hwnd);
            targets = super::focus_targets_with(
                &display_settings(st),
                &st.groups,
                st.view.page,
                st.dpi,
                w,
                h,
                st.view.scroll,
            )
            .unwrap_or_default();
        }
        super::set_focus_ring(
            st.focus_visible
                .then(|| targets.get(index).map(|v| v.1))
                .flatten(),
        );
    } else {
        super::set_focus_ring(None);
    }
    invalidate(hwnd);
}

fn status_caption(st: &State) -> Option<(String, bool)> {
    displayed_caption(st.view.page, st.page.caption(), &st.notice)
}

fn page_max_scroll(st: &State, width: i32, height: i32) -> i32 {
    let Ok(content) = super::content_height_with(
        &st.settings, &st.groups, st.view.page, st.dpi, width, height,
    ) else { return 0 };
    super::scroll_with_bottom_padding(
        content,
        height,
        super::caption_bottom_padding(st.dpi, status_caption(st).is_some()),
    )
}

fn caption_contains(st: &State, point: (i32, i32), width: i32, height: i32) -> bool {
    let bar = super::caption_bar_rect(st.dpi, width, height);
    status_caption(st).is_some()
        && point.0 as f32 >= bar.left && (point.0 as f32) < bar.right
        && point.1 as f32 >= bar.top && (point.1 as f32) < bar.bottom
}

fn clamp_scroll(st: &mut State, hwnd: HWND) {
    sync_look_state(st);
    let (w, h) = client_size(hwnd);
    let max = page_max_scroll(st, w, h);
    st.view.scroll = st.view.scroll.clamp(0, max);
}

/// All Settings-process writes share this boundary. Protocol writers mutate the
/// freshly merged copy inside the lock, after the usual protocol ownership rules.
fn write_settings(
    path: &Path,
    edits: Option<(&Settings, &Settings)>,
    update: impl FnOnce(&mut Settings) -> std::io::Result<()>,
) -> std::io::Result<Settings> {
    write_settings_if(path, edits, |settings| {
        update(settings)?;
        Ok(true)
    })
}

/// Withdrawals that no longer own the pending slot must not create an extra save
/// (or replace the existing .bak). Check ownership on the fresh copy under the lock.
fn write_settings_if(
    path: &Path,
    edits: Option<(&Settings, &Settings)>,
    update: impl FnOnce(&mut Settings) -> std::io::Result<bool>,
) -> std::io::Result<Settings> {
    let _write = COLOR_SETTINGS_WRITE.lock().unwrap();
    let latest = settings::load_file(path)
        .or_else(|| settings::load_file(&crate::model::backup_path(path)))
        // Failed reads must not replace the window's known values with defaults.
        .unwrap_or_else(|| edits.map_or_else(Settings::default, |(base, _)| base.clone()));
    crate::tint::set_blur(latest.background_blur_enabled, latest.background_blur_radius);
    let mut updated = match edits {
        Some((base, edited)) => {
            super::settings_merge::merge(base, edited, &latest).map_err(std::io::Error::other)?
        }
        None => latest,
    };
    if update(&mut updated)? {
        settings::save(path, &updated)?;
    }
    Ok(updated)
}

fn accept_settings(st: &mut State, stored: Settings) {
    crate::lang::init(stored.language);
    st.base = stored.clone();
    st.settings = stored;
    st.page.refresh_globals(color_state::Globals::from_settings(&st.settings));
    sync_look_state(st);
}

fn save_with(
    st: &mut State,
    update: impl FnOnce(&mut Settings) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let stored = write_settings(&st.path, Some((&st.base, &st.settings)), update)?;
    accept_settings(st, stored);
    Ok(())
}

fn save(st: &mut State) {
    if let Err(e) = save_with(st, |_| Ok(())) {
        eprintln!("corral: cannot save settings: {e}");
    }
}

/// Refresh only the values the activation handler already refreshed. Keep drafts
/// on other pages, and mark both refreshed fields as read rather than user edits.
fn refresh_visible_settings(st: &mut State, stored: &Settings) -> bool {
    let changed = (st.settings.tabs_style, st.settings.disabled) != (stored.tabs_style, stored.disabled);
    st.settings.tabs_style = stored.tabs_style;
    st.settings.disabled = stored.disabled;
    st.base.tabs_style = stored.tabs_style;
    st.base.disabled = stored.disabled;
    changed
}

fn now_ms(st: &State) -> u64 {
    st.clock.elapsed().as_millis() as u64
}
fn scope_target(scope: Scope) -> Option<u64> {
    match scope {
        Scope::All => None,
        Scope::Corral(id) => Some(id),
    }
}
fn color_field(channel: ColorChannel) -> ColorField {
    match channel {
        ColorChannel::Background => ColorField::Background,
        ColorChannel::Text => ColorField::Text,
        ColorChannel::Tint => ColorField::TintColor,
    }
}

/// The colour state the page works on: shared values from the settings this window edits, the
/// Corrals from the layout (legacy tint choices migrated as on load, camouflage-spec 5.2).
fn read_color_data(st: &State) -> (color_state::Globals, Vec<CorralInfo>) {
    let mut corrals = settings::style_request::targets(&st.layout_path).unwrap_or_default();
    for corral in &mut corrals {
        corral.style.migrate_tint_source(st.settings.color, st.settings.desktop_tint_icons_color);
    }
    (color_state::Globals::from_settings(&st.settings), corrals)
}

fn submit_live(st: &mut State, hwnd: HWND, request: settings::style_request::LiveRequest) {
    if st.sender.is_none() {
        st.sender = Some(ColorSender::new(hwnd, st.path.clone()));
    }
    if let Some(sender) = &st.sender {
        sender.submit(request);
    }
}

/// What the colour rows, the sample and the scope header show (stored values plus any draft).
fn sync_look_state(st: &State) {
    let e = st.page.effective();
    let corral = matches!(st.page.scope(), Scope::Corral(_));
    look_pages::set_scope(
        corral.then(|| st.page.title()),
        st.page.own_titles(),
        st.page.scope_has_own_look(),
    );
    look_pages::set_camouflage_override((corral && e.own.blend_icons).then_some(e.blend_icons));
    look_pages::set_effective(&e);
}
fn send_look_reload(st: &State) {
    let request = settings::style_request::ReloadRequest::new(st.layout_path.clone());
    std::thread::spawn(move || {
        let _ = settings::style_request::send_reload(&request);
    });
}
fn flush_look_globals(st: &mut State) {
    st.look_pending = false;
    st.look_last_send = Some(std::time::Instant::now());
    save(st);
    crate::tint::set_blur(
        st.settings.background_blur_enabled,
        st.settings.background_blur_radius,
    );
    super::camouflage_preview::refresh_blur_sample();
    send_look_reload(st);
}
fn look_slider_value(st: &State, kind: SliderKind) -> i32 {
    match kind {
        SliderKind::SeeThrough => look_pages::see_through_percent(st.page.effective().see_through),
        SliderKind::Blur => {
            if st.settings.background_blur_enabled {
                look_pages::nearest_blur(st.settings.background_blur_radius) as i32
            } else {
                0
            }
        }
        SliderKind::BlendStrength => {
            look_pages::blend_percent(st.settings.desktop_blend_icon_opacity)
        }
    }
}

// ---- draft frames, commits and cancels (colour-state-spec 3.2, 3.4) ---------------------------

/// Send the open session's latest draft now.
fn send_frame(hwnd: HWND) {
    let Some(st) = state_mut(hwnd) else { return };
    let Some(frame) = st.page.frame() else { return };
    let request = settings::style_request::LiveRequest::new(
        st.layout_path.clone(),
        scope_target(frame.scope),
        frame.session,
        frame.patch,
        false,
    );
    st.framed = Some(frame.session);
    submit_live(st, hwnd, request);
}

/// A new draft value is on the page: repaint, and send a frame at most every 16 ms. Frames the
/// throttle skips are harmless; a commit always carries the page's latest draft.
fn live_frame(hwnd: HWND) {
    let Some(st) = state_mut(hwnd) else { return };
    if st.page.frame().is_none() {
        return;
    }
    let step = st.throttle.offer(now_ms(st));
    match step {
        Step::Send => send_frame(hwnd),
        Step::Wait(ms) => unsafe {
            SetTimer(hwnd, TIMER_LIVE_COLOR, ms.max(1) as u32, None);
        },
    }
}

/// Tell the engine to drop the draft of a session that ends without a commit.
fn cancel_overlay(hwnd: HWND, session: u64, scope: Scope) {
    unsafe {
        let _ = KillTimer(hwnd, TIMER_LIVE_COLOR);
    }
    let Some(st) = state_mut(hwnd) else { return };
    if st.framed == Some(session) {
        st.framed = None;
        let request = settings::style_request::LiveRequest::cancel(st.layout_path.clone(), scope_target(scope), session);
        submit_live(st, hwnd, request);
    }
}

/// Store a commit: the page builds the new copy and hands it to the engine, which writes the
/// layout and settings atomically. A failure comes back as `status::ENGINE_SAVE_FAILED`.
fn send_commit(hwnd: HWND, commit: Commit) {
    let Some(st) = state_mut(hwnd) else { return };
    let layout_path = st.layout_path.clone();
    let mut request = None;
    let outcome = st.page.apply(&commit, &mut |c| {
        request = Some(settings::style_request::LiveRequest::new(
            layout_path.clone(),
            scope_target(c.scope),
            c.session,
            c.patch.clone(),
            true,
        ));
        Ok(())
    });
    unsafe {
        let _ = KillTimer(hwnd, TIMER_LIVE_COLOR);
    }
    let now = now_ms(st);
    st.throttle.flushed(now);
    match (outcome, request) {
        (Ok(()), Some(request)) => {
            if st.framed == Some(commit.session) {
                st.framed = None;
            }
            // `save` writes this copy back: keep its shared colours equal to the page's.
            st.page.globals().write_to(&mut st.settings);
            submit_live(st, hwnd, request);
        }
        _ => {
            // The Corral vanished (or the write was refused): show what is stored.
            reload_color_target(st);
        }
    }
    sync_look_state(st);
}

/// One explicit edit: close any open session first, then store the edit.
fn commit_edit_now(hwnd: HWND, edit: ColorEdit) {
    let commits = match state_mut(hwnd) {
        Some(st) => st.page.commit_edit(edit),
        None => return,
    };
    for commit in commits {
        send_commit(hwnd, commit);
    }
    invalidate(hwnd);
}

/// End the open session: Esc discards, anything else commits when it had an explicit choice.
fn finish_session(hwnd: HWND, cancel: bool) {
    let (session, ended) = {
        let Some(st) = state_mut(hwnd) else { return };
        let session = st.page.session().cloned();
        (session, st.page.end(cancel))
    };
    match ended {
        Ended::Commit(commit) => send_commit(hwnd, commit),
        Ended::Discarded => {
            if let Some(s) = session {
                cancel_overlay(hwnd, s.id, s.scope);
            }
        }
        Ended::Nothing => {}
    }
    if let Some(st) = state_mut(hwnd) {
        sync_look_state(st);
    }
    invalidate(hwnd);
}

/// Open a session for `field` (a session still open commits to its own target first).
fn begin_session(hwnd: HWND, field: ColorField) {
    let closing = match state_mut(hwnd) {
        Some(st) => st.page.begin(field).1,
        None => return,
    };
    if let Some(commit) = closing {
        send_commit(hwnd, commit);
        if let Some(st) = state_mut(hwnd) {
            st.page.begin(field);
        }
    }
}

fn set_look_slider(hwnd: HWND, kind: SliderKind, value: i32, persist: bool) {
    let Some(st) = state_mut(hwnd) else { return };
    if kind == SliderKind::SeeThrough {
        let raw = look_pages::see_through_raw(value);
        if st.page.is_editing() {
            st.page.slide(raw);
            sync_look_state(st);
            if persist {
                finish_session(hwnd, false);
            } else {
                live_frame(hwnd);
            }
        } else if persist {
            // A key step or a plain click: one explicit edit.
            commit_edit_now(hwnd, ColorEdit::SeeThrough(raw));
        } else {
            begin_session(hwnd, ColorField::SeeThrough);
            if let Some(st) = state_mut(hwnd) {
                st.page.slide(raw);
                sync_look_state(st);
            }
            live_frame(hwnd);
        }
    } else {
        if matches!(st.page.scope(), Scope::Corral(_)) && st.view.page == Page::Personalization {
            return;
        }
        if kind == SliderKind::Blur && !persist {
            // Re-blurring the wallpaper on every move froze the window; blur applies on release.
            invalidate_look_slider(hwnd, kind);
            return;
        }
        match kind {
            SliderKind::Blur => {
                let radius = look_pages::blur_radius(value.clamp(0, 4) as usize);
                st.settings.background_blur_radius = radius as f32;
                st.settings.background_blur_enabled = radius > 0;
            }
            SliderKind::BlendStrength => {
                st.settings.desktop_blend_icon_opacity = look_pages::blend_raw(value)
            }
            _ => {}
        }
        let elapsed = st
            .look_last_send
            .map(|t| t.elapsed())
            .unwrap_or(LIVE_INTERVAL);
        if persist || elapsed >= LIVE_INTERVAL {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_LOOK);
            }
            flush_look_globals(st);
        } else {
            st.look_pending = true;
            unsafe {
                SetTimer(
                    hwnd,
                    TIMER_LOOK,
                    (LIVE_INTERVAL - elapsed).as_millis().max(1) as u32,
                    None,
                );
            }
        }
    }
    invalidate(hwnd);
}
fn invalidate_look_slider(hwnd: HWND, kind: SliderKind) {
    if let Some(st) = state_mut(hwnd) {
        st.look_dirty = Some(kind);
    }
    invalidate(hwnd);
}

/// Colour swatch picks: presets and Auto are one explicit edit; Custom opens the popover; the
/// eyedropper previews on the desktop and stores one choice when the pick ends.
fn color_choice(hwnd: HWND, channel: ColorChannel, choice: ColorChoice, anchor: (i32, i32)) {
    match choice {
        ColorChoice::Auto => commit_edit_now(hwnd, ColorEdit::TextAuto),
        ColorChoice::Preset(index) => {
            if let Some(color) = look_pages::preset(channel, index) {
                commit_edit_now(
                    hwnd,
                    match channel {
                        ColorChannel::Background => ColorEdit::Background(color),
                        ColorChannel::Text => ColorEdit::TextCustom(color),
                        ColorChannel::Tint => ColorEdit::TintColor(color),
                    },
                );
            }
        }
        ColorChoice::Custom => {
            let mut screen = windows::Win32::Foundation::POINT { x: anchor.0, y: anchor.1 };
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut screen);
            }
            open_popover(hwnd, channel, screen);
        }
        ColorChoice::Eyedropper => {
            begin_session(hwnd, color_field(channel));
            let picked = crate::screen_picker::pick_with_preview(hwnd, |color| {
                if let Some(st) = state_mut(hwnd) {
                    st.page.preview(color);
                    sync_look_state(st);
                }
                live_frame(hwnd);
                invalidate(hwnd);
            });
            if let Some(color) = picked {
                if let Some(st) = state_mut(hwnd) {
                    st.page.choose(color);
                }
            }
            finish_session(hwnd, picked.is_none());
        }
    }
}

/// The Color popover under the Custom swatch (colour-state-spec 3.3): opening writes nothing,
/// Esc discards, closing commits only after an explicit choice.
fn open_popover(hwnd: HWND, channel: ColorChannel, screen: windows::Win32::Foundation::POINT) {
    begin_session(hwnd, color_field(channel));
    let opened = state_mut(hwnd).and_then(|st| {
        let s = st.page.session()?;
        Some((s.start, st.theme.light, matches!(s.scope, Scope::Corral(_)) && !s.was_own))
    });
    let Some((opening, light, inherited)) = opened else { return };
    let mut live = |event: color_popover::Live| {
        if let Some(st) = state_mut(hwnd) {
            match event {
                color_popover::Live::Preview(color) => st.page.preview(color),
                color_popover::Live::Choose(color) => st.page.choose(color),
            };
            sync_look_state(st);
        }
        live_frame(hwnd);
        invalidate(hwnd);
    };
    let result = color_popover::show(
        hwnd,
        RECT { left: screen.x, top: screen.y, right: screen.x + 1, bottom: screen.y + 1 },
        opening,
        light,
        inherited.then_some(crate::lang::tr(color_popover::INHERITED_CAPTION)),
        &mut live,
    );
    finish_session(hwnd, result.cancelled);
    run_pending_focus(hwnd);
}

/// Put the shared colours of `settings` back to what is stored (after a failed commit).
fn restore_shared_colors(settings: &mut Settings, stored: &Settings) {
    color_state::Globals::from_settings(stored).write_to(settings);
}

/// A save did not go through: show what is stored and the error caption (colour-state-spec 3.4).
fn caption_failed(st: &mut State, hwnd: HWND, caption: Caption) {
    // `send_commit` copied the failed shared colours into this window's settings; put the stored
    // ones back before anything saves them.
    let disk = settings::load_with_backup(&st.path);
    restore_shared_colors(&mut st.settings, &disk);
    restore_shared_colors(&mut st.base, &disk);
    let (globals, corrals) = read_color_data(st);
    st.page.save_failed(globals, corrals, caption);
    sync_look_state(st);
    invalidate(hwnd);
}

fn reset_appearance(hwnd: HWND) {
    let (light, target, own) = match state_mut(hwnd) {
        Some(st) => (
            st.theme.light,
            match st.page.scope() {
                Scope::Corral(id) => Some((id, st.page.title())),
                Scope::All => None,
            },
            st.page.own_titles(),
        ),
        None => return,
    };
    let Some(action) = super::appearance_reset::show(hwnd, light, target, &own) else {
        return;
    };
    // The user confirmed after any session ended; a session cannot be open behind the dialog.
    finish_session(hwnd, false);
    let sender = state_mut(hwnd).and_then(|st| st.sender.take());
    drop(sender);
    match run_style_request(hwnd, action) {
        Ok(()) => {
            if let Some(st) = state_mut(hwnd) {
                st.page.clear_caption();
                reload_color_target(st);
            }
        }
        Err(_) => {
            if let Some(st) = state_mut(hwnd) {
                caption_failed(st, hwnd, Caption::SaveFailed);
            }
        }
    }
    invalidate(hwnd);
}
fn look_action(hwnd: HWND, action: LookAction, point: (i32, i32)) {
    match action {
        LookAction::Style(cmd) => {
            if state_mut(hwnd).is_some_and(|st| st.page.scope() == Scope::All) {
                apply_style_command(hwnd, cmd);
            }
        }
        LookAction::CamouflageMode(value) => {
            if let Some(Scope::Corral(id)) = state_mut(hwnd).map(|st| st.page.scope()) {
                let value = match value {
                    0 => None,
                    1 => Some(true),
                    2 => Some(false),
                    _ => return,
                };
                match run_style_request(hwnd, settings::style_request::Action::SetCamouflage { id, value }) {
                    Ok(()) => {
                        if let Some(st) = state_mut(hwnd) {
                            reload_color_target(st);
                        }
                    }
                    Err(_) => {
                        if let Some(st) = state_mut(hwnd) {
                            caption_failed(st, hwnd, Caption::SaveFailed);
                        }
                    }
                }
            }
        }
        LookAction::TintMode(value) => {
            if let Some(mode) = TintMode::from_index(value) {
                commit_edit_now(hwnd, ColorEdit::TintMode(mode));
            }
        }
        LookAction::Slider { kind, left, right } => set_look_slider(
            hwnd,
            kind,
            look_pages::slider_value_at(kind, point.0, left, right),
            true,
        ),
        LookAction::Color { channel, choice, anchor } => color_choice(hwnd, channel, choice, anchor),
    }
    invalidate(hwnd);
}

fn display_settings(st: &State) -> Settings {
    sync_look_state(st);
    let mut s = st.settings.clone();
    if st.view.page == Page::Camouflage {
        return s;
    }
    // The rows and the sample read the scope's effective values, draft included.
    let e = st.page.effective();
    s.color = e.color;
    s.text_color = e.text_color;
    s.text_color_auto = e.text_auto;
    s.transparency_factor = e.see_through;
    s.desktop_blend_icons = e.blend_icons;
    s.desktop_blend_corral_backgrounds = e.blend_background;
    s.desktop_tint_icons = e.tint_icons;
    s.desktop_tint_icons_color = e.tint_color;
    s.desktop_tint_icons_color_source = e.tint_source.as_str().into();
    s
}

/// The pictures of this page may move: Windows' animations are on, this window is in front and somebody is there.
fn pictures_play(hwnd: HWND) -> bool {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: plain queries; `last` has its size set.
    unsafe {
        super::scenes::any() && crate::motion::animations_enabled() && GetForegroundWindow() == hwnd && !IsIconic(hwnd).as_bool()
            && !(GetLastInputInfo(&mut last).as_bool() && GetTickCount().wrapping_sub(last.dwTime) > PICTURES_IDLE_MS)
    }
}

fn start_pictures(hwnd: HWND) {
    if pictures_play(hwnd) { crate::app::frames::start(hwnd, PICTURES) }
}

/// One frame of the moving pictures, painted into the window on its own: nothing else on the page changes.
fn picture_frame(hwnd: HWND, st: &mut State) {
    use crate::app::frames;
    if !frames::wanted(hwnd, PICTURES) { return }
    let now = crate::motion::now_ms();
    let play = pictures_play(hwnd);
    if play && now - st.picture_at < PICTURE_FRAME_MS { return frames::done(hwnd, PICTURES) }
    st.picture_at = now;
    let (w, h) = client_size(hwnd);
    let below = super::caption_bottom_padding(st.dpi, st.caption_visible);
    let again = if play {
        super::scenes::frame(RectF::new(0.0, 0.0, w as f32, (h - below) as f32), super::pointer())
    } else {
        frames::stop(hwnd, PICTURES);
        super::scenes::stop()
    };
    if let Some(surface) = st.surface.as_mut().filter(|s| s.width() == w as u32 && s.height() == h as u32) {
        if super::scenes::paint(surface, &again).is_ok() {
            // SAFETY: the window's own DC, released below; the surface DC is a live memory DC of the same size.
            unsafe {
                let dc = GetDC(hwnd);
                for ((_, r, _), _) in &again {
                    let (x, y) = (r.left as i32, r.top as i32);
                    let _ = BitBlt(dc, x, y, r.right as i32 - x, r.bottom as i32 - y, surface.dc(), x, y, SRCCOPY);
                }
                ReleaseDC(hwnd, dc);
            }
        }
    }
    frames::done(hwnd, PICTURES);
}

fn paint(hwnd: HWND, st: &mut State) {
    let (w, h) = client_size(hwnd);
    if w <= 0 || h <= 0 {
        return;
    }
    let caption = status_caption(st);
    let caption_changed = st.caption_visible != caption.is_some();
    if caption_changed {
        // Captions can disappear asynchronously; discard their extra scroll range on this frame.
        clamp_scroll(st, hwnd);
    }
    st.caption_visible = caption.is_some();
    let size_ok = st
        .surface
        .as_ref()
        .is_some_and(|s| s.width() == w as u32 && s.height() == h as u32);
    if !size_ok {
        st.surface = Surface::new(w as u32, h as u32).ok();
    }
    if st.view.page == Page::Camouflage {
        super::camouflage_preview::enter();
    }
    let shown = display_settings(st);
    if st.focus_visible {
        let targets = super::focus_targets_with(
            &shown,
            &st.groups,
            st.view.page,
            st.dpi,
            w,
            h,
            st.view.scroll,
        )
        .unwrap_or_default();
        super::set_focus_ring(st.focus_index.and_then(|i| targets.get(i).map(|v| v.1)));
    }
    let Some(surface) = st.surface.as_mut() else {
        return;
    };
    let shown_look = st.page.effective();
    let partial = if let Some(kind) = st.look_dirty.take().filter(|_| size_ok && !caption_changed) {
        matches!(
            super::render_look_slider_row(
                surface,
                &st.view,
                &shown,
                &st.theme,
                st.dpi,
                Some(&shown_look),
                kind
            ),
            Ok(Some(_))
        )
    } else {
        false
    };
    if !partial {
        let _ = super::render_settings_editor(
            surface,
            &st.view,
            &shown,
            &st.groups,
            &st.theme,
            st.dpi,
            Some(&shown_look),
        );
    }
    if let Some((caption, error)) = caption {
        let bar = super::caption_bar_rect(st.dpi, w, h);
        let theme = super::kit::theme::Theme::new(st.theme.light);
        let _ = surface.draw(|ctx| {
            ctx.fill_rect(bar, st.theme.panel_bg)?;
            ctx.fill_rect(
                RectF::new(bar.left, bar.top, bar.right, bar.top + 1.0),
                theme.border_subtle,
            )?;
            ctx.draw_text(
                &caption,
                RectF::new(
                    bar.left + sc(24.0, st.dpi) as f32,
                    bar.top + 1.0,
                    bar.right - sc(40.0, st.dpi) as f32,
                    bar.bottom,
                ),
                &super::kit::theme::Type::Caption.style(
                    st.dpi, if error { theme.danger } else { theme.secondary },
                ),
            )
        });
    }
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: standard BeginPaint/EndPaint pair; the surface DC is a live memory DC of the same size.
    unsafe {
        let hdc = BeginPaint(hwnd, &mut ps);
        let r = ps.rcPaint;
        let _ = BitBlt(
            hdc,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            surface.dc(),
            r.left,
            r.top,
            SRCCOPY,
        );
        let _ = EndPaint(hwnd, &ps);
    }
    let lay = if st.view.page == Page::Camouflage {
        super::layout_page(
            st.view.page,
            &shown,
            st.dpi,
            w as f32,
            h as f32,
            st.view.scroll,
        )
        .ok()
    } else {
        None
    };
    super::camouflage_preview::sync(hwnd, lay.as_ref(), st.dpi);
}

/// Settings choices use a D2D surface owned by the popup monitor, never a stretched menu bitmap.
struct ChoicePopup {
    labels: Vec<String>,
    values: Vec<i64>,
    enabled: Vec<bool>,
    checked: Vec<bool>,
    width_dip: f32,
    keyboard_visible: bool,
    selected: usize,
    hover: Option<usize>,
    result: Option<i64>,
    done: bool,
    dpi: u32,
    theme: Theme,
    surface: Option<Surface>,
    search: String,
    last_key: Option<std::time::Instant>,
    first: usize,
}
fn popup_geometry(
    anchor: (i32, i32),
    work: RECT,
    dpi: u32,
    width: f32,
    count: usize,
) -> (i32, i32, i32, i32) {
    let w = sc(width, dpi).min((work.right - work.left).max(1));
    let h = sc(8.0 + count as f32 * 34.0, dpi).min((work.bottom - work.top).max(1));
    (
        anchor.0.clamp(work.left, (work.right - w).max(work.left)),
        anchor.1.clamp(work.top, (work.bottom - h).max(work.top)),
        w,
        h,
    )
}
fn popup_row_rect(
    index: usize,
    first: usize,
    dpi: u32,
    w: i32,
    h: i32,
) -> Option<crate::render::RectF> {
    let row = index.checked_sub(first)?;
    let y = sc(4.0 + row as f32 * 34.0, dpi);
    let bottom = y + sc(32.0, dpi);
    (bottom <= h).then(|| {
        crate::render::RectF::new(
            sc(4.0, dpi) as f32,
            y as f32,
            (w - sc(4.0, dpi)) as f32,
            bottom as f32,
        )
    })
}
fn popup_row_at(
    enabled: &[bool],
    first: usize,
    dpi: u32,
    point: (i32, i32),
    w: i32,
    h: i32,
) -> Option<usize> {
    (first..enabled.len()).find(|&i| {
        enabled[i]
            && popup_row_rect(i, first, dpi, w, h).is_some_and(|r| {
                point.0 as f32 >= r.left
                    && (point.0 as f32) < r.right
                    && point.1 as f32 >= r.top
                    && (point.1 as f32) < r.bottom
            })
    })
}
fn draw_choice_popup(
    ctx: &crate::render::Ctx,
    st: &ChoicePopup,
    w: i32,
    h: i32,
) -> windows::core::Result<()> {
    use crate::render::{Align, RectF, TextStyle};
    let scale = st.dpi as f32 / 96.0;

    let r = RectF::new(0.0, 0.0, w as f32, h as f32);
    ctx.clear(st.theme.group_fill);
    ctx.framed_rounded_rect(r, 8.0 * scale, scale, st.theme.group_fill, st.theme.group_outline)?;
    for (i, label) in st.labels.iter().enumerate().skip(st.first) {
        let Some(r) = popup_row_rect(i, st.first, st.dpi, w, h) else {
            break;
        };
        if st.enabled[i] && st.checked[i] {
            ctx.fill_rounded_rect(r, 4.0 * scale, st.theme.nav_selected)?;
        } else if st.enabled[i]
            && (st.hover == Some(i) || (st.keyboard_visible && i == st.selected))
        {
            ctx.fill_rounded_rect(r, 4.0 * scale, st.theme.nav_hover)?;
        }
        if st.checked[i] {
            ctx.fill_rounded_rect(
                RectF::new(
                    r.left + 8.0 * scale,
                    r.top + 8.0 * scale,
                    r.left + 11.0 * scale,
                    r.top + 24.0 * scale,
                ),
                1.5 * scale,
                st.theme.accent,
            )?;
        }
        ctx.draw_text_cached(
            label,
            RectF::new(
                r.left + 23.0 * scale,
                r.top,
                r.right - 12.0 * scale,
                r.bottom,
            ),
            &TextStyle {
                family: super::kit::theme::font_family(),
                size_px: 14.0 * scale,
                weight: 400,
                color: if !st.enabled[i] {
                    st.theme.nav_text_disabled
                } else if label.starts_with(crate::lang::tr("Delete")) || label.starts_with(crate::lang::tr("Remove")) {
                    super::kit::theme::Theme::new(st.theme.light).danger
                } else {
                    st.theme.header_text
                },
                align: Align::Left,
                shadow: None,
            },
        )?;
    }
    Ok(())
}

fn popup_paint(hwnd: HWND, st: &mut ChoicePopup) {
    let (w, h) = client_size(hwnd);
    if !st
        .surface
        .as_ref()
        .is_some_and(|s| s.width() == w as u32 && s.height() == h as u32)
    {
        st.surface = Surface::new(w as u32, h as u32).ok();
    }
    if let Some(mut surface) = st.surface.take() {
        let _ = surface.draw(|ctx| draw_choice_popup(ctx, st, w, h));
        let mut ps = PAINTSTRUCT::default();
        unsafe {
            let dc = BeginPaint(hwnd, &mut ps);
            let _ = BitBlt(dc, 0, 0, w, h, surface.dc(), 0, 0, SRCCOPY);
            let _ = EndPaint(hwnd, &ps);
        }
        st.surface = Some(surface);
    }
}
extern "system" fn choice_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        unsafe {
            let cs = &*(lp.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return LRESULT(1);
    }
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ChoicePopup;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    let st = unsafe { &mut *ptr };
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            popup_paint(hwnd, st);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            st.keyboard_visible = false;
            st.hover = {
                let (w, h) = client_size(hwnd);
                popup_row_at(&st.enabled, st.first, st.dpi, point_of(lp), w, h)
            };
            invalidate(hwnd);
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(i) = {
                let (w, h) = client_size(hwnd);
                popup_row_at(&st.enabled, st.first, st.dpi, point_of(lp), w, h)
            } {
                st.result = Some(st.values[i]);
                st.done = true;
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            st.keyboard_visible = true;
            match wp.0 {
                0x1b => st.done = true,
                0x0d | 0x20 if st.enabled[st.selected] => {
                    st.result = Some(st.values[st.selected]);
                    st.done = true;
                }
                0x26 => st.selected = popup_next_enabled(&st.enabled, st.selected, false),
                0x28 => st.selected = popup_next_enabled(&st.enabled, st.selected, true),
                0x24 => st.selected = st.enabled.iter().position(|v| *v).unwrap_or(st.selected),
                0x23 => st.selected = st.enabled.iter().rposition(|v| *v).unwrap_or(st.selected),
                _ => {}
            }
            let rows =
                ((client_size(hwnd).1 - sc(8.0, st.dpi)) / sc(34.0, st.dpi).max(1)).max(1) as usize;
            if st.selected < st.first {
                st.first = st.selected;
            } else if st.selected >= st.first + rows {
                st.first = st.selected + 1 - rows;
            }
            invalidate(hwnd);
            return LRESULT(0);
        }
        WM_CHAR => {
            st.keyboard_visible = true;
            if let Some(c) = char::from_u32(wp.0 as u32).filter(|c| !c.is_control()) {
                if st
                    .last_key
                    .is_none_or(|t| t.elapsed() > std::time::Duration::from_millis(900))
                {
                    st.search.clear();
                }
                st.last_key = Some(std::time::Instant::now());
                st.search.push(c);
                if let Some(i) = st.labels.iter().enumerate().position(|(i, l)| {
                    st.enabled[i] && l.to_lowercase().starts_with(&st.search.to_lowercase())
                }) {
                    st.selected = i;
                    st.first = i;
                    invalidate(hwnd);
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xffff) as i16;
            st.first = if delta > 0 {
                st.first.saturating_sub(3)
            } else {
                (st.first + 3).min(st.labels.len().saturating_sub(1))
            };
            invalidate(hwnd);
            return LRESULT(0);
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            crate::render::clear_text_measurements();
            st.theme = system_theme();
            st.surface = None;
            invalidate(hwnd);
            return LRESULT(0);
        }
        WM_KILLFOCUS | WM_CLOSE => {
            st.done = true;
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            st.dpi = (wp.0 & 0xffff) as u32;
            st.surface = None;
            let r = unsafe { &*(lp.0 as *const RECT) };
            let work = monitor_work(hwnd);
            let (x, y, w, h) =
                popup_geometry((r.left, r.top), work, st.dpi, st.width_dip, st.labels.len());
            unsafe {
                let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            invalidate(hwnd);
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
fn popup_next_enabled(enabled: &[bool], current: usize, forward: bool) -> usize {
    if forward {
        (current + 1..enabled.len())
            .find(|i| enabled[*i])
            .unwrap_or(current)
    } else {
        (0..current).rev().find(|i| enabled[*i]).unwrap_or(current)
    }
}

fn pick_choice(hwnd: HWND, field: Field, current: i64, anchor_client: (i32, i32)) -> Option<i64> {
    let choices = combo_choices(field, current);
    let enabled = vec![true; choices.len()];
    let checked = choices.iter().map(|(_, v)| *v == current).collect();
    let theme = state_mut(hwnd)
        .map(|s| s.theme)
        .unwrap_or_else(system_theme);
    show_choice_items(hwnd, choices, enabled, checked, anchor_client, theme)
}

fn show_choice_items(
    hwnd: HWND,
    choices: Vec<(String, i64)>,
    enabled: Vec<bool>,
    checked: Vec<bool>,
    anchor_client: (i32, i32),
    theme: Theme,
) -> Option<i64> {
    use windows::Win32::Graphics::Gdi::{
        ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    if choices.is_empty() || !enabled.iter().any(|v| *v) {
        return None;
    }
    let mut point = windows::Win32::Foundation::POINT {
        x: anchor_client.0,
        y: anchor_client.1,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut point);
    }
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    let mut work = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi, mut ydpi) = (96, 96);
    unsafe {
        let _ = GetMonitorInfoW(monitor, &mut work);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut ydpi);
    }
    let width = choices
        .iter()
        .map(|(label, _)| {
            crate::render::measure_text(label, super::kit::theme::font_family(), 14.0, 400)
                .map(|v| v.0 + 48.0)
                .unwrap_or(220.0)
        })
        .fold(220.0, f32::max);
    let (x, y, w, h) = popup_geometry((point.x, point.y), work.rcWork, dpi, width, choices.len());
    let mut state = Box::new(ChoicePopup {
        selected: checked
            .iter()
            .enumerate()
            .position(|(i, v)| *v && enabled[i])
            .unwrap_or_else(|| enabled.iter().position(|v| *v).unwrap()),
        enabled,
        checked,
        width_dip: width,
        keyboard_visible: false,
        labels: choices.iter().map(|(s, _)| s.clone()).collect(),
        values: choices.iter().map(|(_, v)| *v).collect(),
        hover: None,
        result: None,
        done: false,
        dpi,
        theme,
        surface: None,
        search: String::new(),
        last_key: None,
        first: 0,
    });
    unsafe {
        let instance = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default();
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(choice_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: w!("CorralSettingsChoices"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let popup = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("CorralSettingsChoices"),
            w!(""),
            WS_POPUP,
            x,
            y,
            w,
            h,
            hwnd,
            None,
            instance,
            Some((&mut *state as *mut ChoicePopup).cast()),
        )
        .ok()?;
        let corner = 2i32;
        let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(
            popup,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(33),
            (&corner as *const i32).cast(),
            4,
        );
        let _ = ShowWindow(popup, SW_SHOW);
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(popup);
        let mut msg = MSG::default();
        while !state.done {
            let status = GetMessageW(&mut msg, None, 0, 0);
            if status.0 == -1 {
                break;
            }
            if status.0 == 0 || msg.message == WM_QUIT {
                PostQuitMessage(msg.wParam.0 as i32);
                break;
            }
            if matches!(msg.message, WM_LBUTTONDOWN | WM_RBUTTONDOWN) && msg.hwnd != popup {
                state.done = true;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = DestroyWindow(popup);
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd);
    }
    state.result
}

fn spacing_spec(value: u32) -> crate::dialog::DialogSpec {
    let mut spec = crate::dialog::DialogSpec::new(
        crate::lang::tr("Corral spacing"),
        crate::lang::tr("Enter a whole number from 0 to 100."),
        crate::lang::tr("Save"),
    );
    spec.field = Some(crate::dialog::Field {
        label: crate::lang::tr("Pixels apart").into(),
        value: value.to_string(),
        hint: crate::lang::tr("0–100 pixels").into(),
        required: false,
        max_chars: 0,
    });
    spec
}
fn disable_corral_spec() -> crate::dialog::DialogSpec {
    crate::dialog::DialogSpec::new(
        crate::lang::tr("Turn off Corral?"),
        crate::lang::tr("Your Corrals and Gates are hidden and Windows shows the desktop icons. To turn Corral back on, use its icon in the notification area or this page, and everything returns to where it was. Your files are not touched."),
        crate::lang::tr("Turn off"),
    )
}
fn start_with_windows_failed(hwnd: HWND) {
    let light = state_mut(hwnd).map(|st| st.theme.light).unwrap_or_else(|| system_theme().light);
    crate::dialog::show(hwnd, light, crate::dialog::DialogSpec::new(
        crate::lang::tr("Start with Windows"),
        crate::lang::tr("Windows did not accept the change, so nothing changed. Try again, or check that the Task Scheduler service is running."),
        "OK",
    ));
}
/// Light theme, layout file, settings file.
fn files_of(hwnd: HWND) -> Option<(bool, PathBuf, PathBuf)> {
    state_mut(hwnd).map(|st| (st.theme.light, st.layout_path.clone(), st.path.clone()))
}
fn update_spec(tag: &str) -> crate::dialog::DialogSpec {
    let mut spec = crate::dialog::DialogSpec::new(
        crate::trf!("Update Corral to {}?", tag),
        crate::lang::tr("Corral downloads it from GitHub, checks the file and restarts, so your desktop icons show for a moment. Your Corrals and settings are copied first. If the new version doesn't start, Corral goes back to this one."),
        crate::lang::tr("Update"),
    );
    spec.left_action = Some(crate::lang::tr("What's new").into());
    spec
}
fn update_clicked(hwnd: HWND) {
    use crate::dialog::Action;
    let crate::update::State::Available(release) = crate::update::state() else {
        crate::update::check(hwnd);
        return;
    };
    let Some((light, layout, settings)) = files_of(hwnd) else { return };
    if !std::env::current_exe().is_ok_and(|exe| crate::update::replaces_itself(&exe)) {
        crate::removal::browse(hwnd, &release.page());
        return;
    }
    match crate::dialog::show(hwnd, light, update_spec(&release.tag)).action {
        Action::Primary => crate::update::install(hwnd, release, layout, settings),
        Action::Left => crate::removal::browse(hwnd, &release.page()),
        _ => {}
    }
}
fn confirm_disable(hwnd: HWND) -> bool {
    let light = state_mut(hwnd)
        .map(|st| st.theme.light)
        .unwrap_or_else(|| system_theme().light);
    crate::dialog::show(hwnd, light, disable_corral_spec()).action == crate::dialog::Action::Primary
}

fn on_click(hwnd: HWND, point: (i32, i32)) {
    // SAFETY: the pointer is valid while the window exists; no reference is held across the modal calls below.
    let (hit, dpi, width, height, scroll, page) = {
        let st = unsafe { &*state_ptr(hwnd) };
        let (w, h) = client_size(hwnd);
        if caption_contains(st, point, w, h) {
            return;
        }
        let hit = hit_test(
            &display_settings(st),
            st.view.page,
            point,
            st.dpi,
            w,
            h,
            st.view.scroll,
        )
        .unwrap_or(Hit::Nothing);
        (hit, st.dpi, w, h, st.view.scroll, st.view.page)
    };
    if page == Page::Rules && point.0 >= nav_width(dpi) {
        rules_click(hwnd, point);
        return;
    }
    match hit {
        Hit::Update => update_clicked(hwnd),
        Hit::Report => {
            if let Some((light, layout, _)) = files_of(hwnd) {
                crate::report::run(hwnd, light, &layout);
            }
        }
        Hit::RemoveCorral => {
            if let Some((light, layout, settings)) = files_of(hwnd) {
                if crate::removal::run(hwnd, light, &layout, &settings) {
                    // not through WM_CLOSE: nothing may write the settings again
                    std::process::exit(0);
                }
            }
        }
        Hit::OpenSettingsFolder => {
            if let Some(st) = state_mut(hwnd) {
                if let Some(folder) = st.path.parent() {
                    unsafe {
                        let _ = windows::Win32::UI::Shell::ShellExecuteW(
                            hwnd,
                            w!("open"),
                            &HSTRING::from(folder.as_os_str()),
                            None,
                            None,
                            SW_SHOWNORMAL,
                        );
                    }
                }
            }
        }
        Hit::AnimationMode(mode) => {
            if let Some(st) = state_mut(hwnd) {
                super::content::apply_animation(&mut st.settings, mode);
                save(st);
                invalidate(hwnd);
            }
        }
        Hit::FoldMode(mode) => {
            if let Some(st) = state_mut(hwnd) {
                super::content::apply_fold_open_mode(&mut st.settings, mode);
                save(st);
                invalidate(hwnd);
            }
        }
        Hit::Expander(page, title) => {
            super::toggle_expander(page, title);
            if let Some(st) = state_mut(hwnd) {
                if !super::desktop_pages::owns(page) {
                    clamp_scroll(st, hwnd);
                }
                let (w, h) = client_size(hwnd);
                if let Ok(lay) = super::layout_page(
                    page,
                    &st.settings,
                    st.dpi,
                    w as f32,
                    h as f32,
                    st.view.scroll,
                ) {
                    if let Some(row) = lay.sections.iter().flat_map(|s| &s.rows).find(|r| {
                        r.row.text == title && r.row.kind == super::content::RowKind::Expander
                    }) {
                        if super::expander_open(page, &row.row) {
                            let scale = st.dpi as f32 / 96.0;
                            let offset = st.view.scroll as f32;
                            let header = crate::render::RectF::new(
                                row.x / scale,
                                (row.y + offset) / scale,
                                (row.x + row.w) / scale,
                                (row.y + sc(48.0, st.dpi) as f32 + offset) / scale,
                            );
                            let first = crate::render::RectF::new(
                                header.left,
                                header.bottom,
                                header.right,
                                header.bottom + 16.0,
                            );
                            let max = page_max_scroll(st, w, h) as f32 / scale;
                            let viewport = h - super::caption_bottom_padding(st.dpi, status_caption(st).is_some());
                            st.view.scroll = (super::kit::layout::expand_scroll(
                                offset / scale,
                                header,
                                first,
                                viewport as f32 / scale,
                                max,
                            ) * scale)
                                .round() as i32;
                        }
                    }
                }
            }
            invalidate(hwnd);
        }
        Hit::SpacingStep(delta) => {
            if let Some(st) = state_mut(hwnd) {
                if super::adjust_spacing(&mut st.settings, delta) {
                    save(st);
                }
            }
            invalidate(hwnd);
        }
        Hit::Spacing => {
            let (theme, value) = {
                let st = unsafe { &*state_ptr(hwnd) };
                (st.theme, st.settings.snap_padding)
            };
            let result = crate::dialog::show(hwnd, theme.light, spacing_spec(value));
            if result.action == crate::dialog::Action::Primary {
                let text = result.text;
                if let Some(n) = super::parse_spacing(&text) {
                    if let Some(st) = state_mut(hwnd) {
                        st.settings.snap_padding = n;
                        st.settings.snap_should_scale = true;
                        save(st);
                        invalidate(hwnd);
                    }
                } else {
                    notify(
                        hwnd,
                        crate::lang::tr("Enter a whole number from 0 to 100. Spacing was not changed."),
                        false,
                    );
                }
            }
        }
        Hit::SwapMonitors => {
            if let Err(message) = run_desk_request(hwnd, crate::desk_setup::Action::SwapMonitors) {
                notify(hwnd, &message, false);
            }
            invalidate(hwnd);
        }
        Hit::SavedDeskSetups => show_desk_setups(hwnd),
        Hit::EditRange { number, anchor } => edit_range(hwnd, number, anchor),
        Hit::NewRange => new_range(hwnd),
        Hit::ColorTarget { anchor } => select_color_target(hwnd, anchor),
        Hit::StyleMenu { .. } => {} // Legacy IDs are no longer reachable from the redesigned pages.
        Hit::ResetAppearance => reset_appearance(hwnd),
        Hit::LookAction(action) => look_action(hwnd, action, point),
        Hit::Nothing => {}
        Hit::Nav(p) | Hit::Goto(p) => {
            // SAFETY: see above.
            let st = unsafe { &mut *state_ptr(hwnd) };
            if st.view.page != p {
                st.view.page = p;
                st.view.scroll = 0;
                if p == Page::Backups {
                    backups::expand(backups::load_tiles(&st.layout_path));
                    backups::set_notice(backups::load_notice(&st.layout_path));
                } else {
                    backups::collapse();
                }
                if p == Page::Rules {
                    enter_rules(st);
                }
                if p == Page::Layout && st.settings.get(Field::LayoutPreserve) == 2 {
                    super::desk_setups::refresh(&st.layout_path);
                }
                if p == Page::Pages {
                    super::ranges::refresh(&st.layout_path);
                }
                if p == Page::Personalization {
                    reload_color_target(st);
                }
                if p == Page::Camouflage {
                    super::camouflage_preview::enter();
                } else {
                    super::camouflage_preview::leave();
                }
                if matches!(p, Page::Tabs | Page::Camouflage | Page::Personalization) {
                    refresh_layout_flags(&st.layout_path);
                }
                invalidate(hwnd);
            }
        }
        Hit::Toggle(field) => {
            if matches!(
                field,
                Field::BlendColorOnMouseover
                    | Field::BlendColorOnActive
                    | Field::BlendUsesTintColor
            ) {
                if let Some(st) = state_mut(hwnd) {
                    let value = i64::from(!st.settings.is_on(field));
                    apply_camouflage(st, super::camouflage_options::Change::Field(field, value));
                }
                invalidate(hwnd);
                return;
            }
            if field == Field::BlurSource {
                if let Some(st) = state_mut(hwnd) {
                    let value = i64::from(!st.settings.background_blur_enabled);
                    apply_camouflage(st, super::camouflage_options::Change::Field(field, value));
                }
                invalidate(hwnd);
                return;
            }
            if field == Field::BlendIcons || field == Field::BlendBackgrounds {
                if let Some(st) = state_mut(hwnd) {
                    let on = !st.settings.is_on(field);
                    st.settings.set(field, i64::from(on));
                    flush_look_globals(st);
                    reload_color_target(st);
                }
                invalidate(hwnd);
                return;
            }
            if field == Field::StartWithWindows {
                if let Err(e) = crate::autostart::set(!crate::autostart::cached()) {
                    eprintln!("corral: Start with Windows: {e}");
                    start_with_windows_failed(hwnd);
                }
                invalidate(hwnd);
                return;
            }
            if field == Field::EnableCorral {
                let enabled = unsafe { &*state_ptr(hwnd) }.settings.is_on(field);
                if enabled && !confirm_disable(hwnd) {
                    return;
                }
            }
            // SAFETY: see above.
            let st = unsafe { &mut *state_ptr(hwnd) };
            if apply_click(&mut st.settings, page, point, dpi, width, height, scroll).is_some() {
                save(st);
                // Corral is turned off or on at once, not at the next 2 s look at the settings file.
                if matches!(page, Page::Personalization | Page::Camouflage) || field == Field::EnableCorral {
                    send_look_reload(st);
                }
                if !super::desktop_pages::owns(page) {
                    clamp_scroll(st, hwnd);
                }
                invalidate(hwnd);
            }
        }
        Hit::Radio(..) => {
            // SAFETY: see above.
            let st = unsafe { &mut *state_ptr(hwnd) };
            if apply_click(&mut st.settings, page, point, dpi, width, height, scroll).is_some() {
                save(st);
                if matches!(page, Page::Personalization | Page::Camouflage) {
                    send_look_reload(st);
                }
                if !super::desktop_pages::owns(page) {
                    clamp_scroll(st, hwnd);
                }
                invalidate(hwnd);
            }
        }
        Hit::BackupLink => {
            // SAFETY: see above.
            let st = unsafe { &mut *state_ptr(hwnd) };
            backups::expand(backups::load_tiles(&st.layout_path));
            backups::set_notice(backups::load_notice(&st.layout_path));
            clamp_scroll(st, hwnd);
            invalidate(hwnd);
        }
        Hit::SaveBackup => save_backup(hwnd),
        Hit::ShortcutArrows { anchor } => shortcut_arrows_menu(hwnd, anchor),
        Hit::LookPreset(index) => pick_look_preset(hwnd, Some(index)),
        Hit::RevertPreset => pick_look_preset(hwnd, None),
        Hit::BackupRestore(index) => open_tile(hwnd, index),
        Hit::BackupMore(index) => backup_more(hwnd, index, point),
        Hit::RuleAction(action) => rules_action(hwnd, action),
        Hit::Combo { field, rect } => {
            let current =
                super::content::choice_value(&unsafe { &*state_ptr(hwnd) }.settings, field);
            // The menu runs a nested message loop; no reference into the state is alive here.
            if let Some(value) = pick_choice(hwnd, field, current, (rect.0, rect.3)) {
                if field == Field::BlendIconOpacity {
                    if let Some(st) = state_mut(hwnd) {
                        apply_camouflage(
                            st,
                            super::camouflage_options::Change::Field(field, value),
                        );
                    }
                    invalidate(hwnd);
                    return;
                }
                // SAFETY: see above.
                let st = unsafe { &mut *state_ptr(hwnd) };
                if value != current {
                    apply_choice(&mut st.settings, field, value);
                    save(st);
                    if field == Field::Language {
                        // the open window, its title included, speaks the new language at once
                        unsafe { let _ = SetWindowTextW(hwnd, &crate::lang::w("Corral Settings")); }
                    }
                    if !super::desktop_pages::owns(page) {
                        clamp_scroll(st, hwnd);
                    }
                }
                invalidate(hwnd);
            }
        }
    }
}

// Layout styling is serialized through the same engine-owned settings-file boundary
// as backups. No UI process writes the layout, and no state borrow crosses a message pump.
fn run_style_request(hwnd: HWND, action: settings::style_request::Action) -> Result<(), String> {
    use settings::style_request::Request;
    let prepared = (|| -> Result<_, String> {
        let Some(st) = state_mut(hwnd) else {
            return Err(crate::lang::tr("The settings window was closed.").into());
        };
        let layout_path = st.layout_path.clone();
        let mut nonce = 0;
        save_with(st, |latest| {
            let previous = latest
                .style_request
                .as_ref()
                .map(|r| r.nonce)
                .max(latest.style_result.as_ref().map(|r| r.nonce));
            nonce = backups::issue_nonce(previous, backups::now_ms());
            latest.style_request = Some(Request {
                nonce,
                layout_path,
                action,
            });
            latest.style_result = None;
            Ok(())
        })
        .map_err(|e| crate::trf!("Cannot request appearance change: {}", e))?;
        Ok((st.path.clone(), nonce))
    })();
    let (path, nonce) = prepared?;
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(hwnd, false);
    }
    let start = std::time::Instant::now();
    let mut result = None;
    loop {
        if !pump_messages() || !unsafe { IsWindow(hwnd) }.as_bool() {
            let _ = write_settings_if(&path, None, |latest| {
                let withdrawn = latest
                    .style_request
                    .as_ref()
                    .is_some_and(|r| r.nonce == nonce);
                if withdrawn {
                    latest.style_request = None;
                }
                Ok(withdrawn)
            });
            if unsafe { IsWindow(hwnd) }.as_bool() {
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(hwnd, true);
                }
            }
            return Err(crate::lang::tr("The settings window was closed.").into());
        }
        let latest = settings::load_with_backup(&path);
        if let Some(answer) = latest.style_result.as_ref().filter(|r| r.nonce == nonce) {
            result = Some((answer.ok, answer.message.clone()));
            if let Some(st) = state_mut(hwnd) {
                accept_settings(st, latest);
            }
            break;
        }
        if start.elapsed().as_millis() >= 5000 {
            // Withdraw only our still-pending request. Never erase another writer's request.
            let latest = write_settings_if(&path, None, |latest| {
                let withdrawn = latest
                    .style_request
                    .as_ref()
                    .is_some_and(|r| r.nonce == nonce);
                if withdrawn {
                    latest.style_request = None;
                }
                Ok(withdrawn)
            });
            if let Some(st) = state_mut(hwnd) {
                if let Ok(latest) = latest {
                    accept_settings(st, latest);
                }
            }
            break;
        }
        unsafe {
            MsgWaitForMultipleObjects(None, false, 50, QS_ALLINPUT);
        }
    }
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(hwnd, true);
    }
    match result {
        Some((true, _)) => Ok(()),
        Some((false, message)) => Err(message),
        None => Err(crate::lang::tr("The engine did not confirm this appearance change.").into()),
    }
}

/// The stored data changed under the page (Backups restore, a reset, a removed Corral, an
/// asynchronous save failure): an open session is cancelled without a commit, the scope stays
/// when its Corral still exists, and the rows show what is stored (colour-state-spec 6).
fn reload_color_target(st: &mut State) {
    if let Some(session) = st.framed.take() {
        let scope = st.page.session().map_or_else(|| st.page.scope(), |s| s.scope);
        if let Some(sender) = &st.sender {
            sender.submit(settings::style_request::LiveRequest::cancel(
                st.layout_path.clone(),
                scope_target(scope),
                session,
            ));
        }
    }
    let (globals, corrals) = read_color_data(st);
    let was_editing = st.page.is_editing();
    st.page.reload(globals, corrals);
    if was_editing {
        color_popover::request_close(true);
    }
    sync_look_state(st);
}

// Corral places these controls inline beneath the blur slider.
fn apply_camouflage(st: &mut State, change: super::camouflage_options::Change) {
    // Apply to the window's own copy: re-reading the file dropped unsaved in-memory changes such as the
    // Camouflage master switch (persisted by the engine), so any click here turned Camouflage off.
    // `save` already merges the engine-owned fields from disk.
    super::camouflage_options::apply(&mut st.settings, change);
    save(st);
    crate::tint::set_blur(
        st.settings.background_blur_enabled,
        st.settings.background_blur_radius,
    );
    super::camouflage_preview::refresh_blur_sample();
    let request = settings::style_request::ReloadRequest::new(st.layout_path.clone());
    std::thread::spawn(move || {
        let _ = settings::style_request::send_reload(&request);
    });
}

fn apply_style_command(hwnd: HWND, cmd: super::style_menus::Cmd) {
    use super::style_menus::{self as menus, Notice};
    if cmd == super::style_menus::Cmd::Blur {
        if let Some(st) = state_mut(hwnd) {
            let on = i64::from(!st.settings.background_blur_enabled);
            apply_camouflage(
                st,
                super::camouflage_options::Change::Field(
                    Field::BlurSource,
                    on,
                ),
            );
        }
        return;
    }
    let notice = {
        let Some(st) = state_mut(hwnd) else { return };
        // Same as apply_camouflage: edit the window's copy so engine-persisted switches are not reverted.
        let Some(notice) = menus::apply(&mut st.settings, cmd) else {
            return;
        };
        save(st);
        // Immediate apply: the file stays the record, the engine skips its 2 s poll.
        let request = settings::style_request::ReloadRequest::new(st.layout_path.clone());
        std::thread::spawn(move || {
            let _ = settings::style_request::send_reload(&request);
        });
        match notice {
            Notice::TitleStaysBelow => {
                // The notice is only shown when a group already sits with its titlebar below.
                let below = crate::model::load_with_backup(&st.layout_path)
                    .map(|l| l.groups.iter().any(|g| g.title_side_last == 1))
                    .unwrap_or(false);
                if below {
                    Notice::TitleStaysBelow
                } else {
                    Notice::None
                }
            }
            other => other,
        }
    };
    match notice {
        Notice::ButtonsHidden => {
            let light = state_mut(hwnd)
                .map(|st| st.theme.light)
                .unwrap_or_else(|| system_theme().light);
            crate::dialog::notice(
                hwnd,
                light,
                crate::lang::tr("Titlebar buttons are hidden"),
                crate::lang::tr("You can still open a Corral's options: right-click its titlebar."),
            );
        }
        Notice::TitleStaysBelow => notify(hwnd, crate::lang::tr(menus::TITLE_STAYS_BELOW_TEXT), true),
        Notice::None => {}
    }
}

fn select_color_target(hwnd: HWND, anchor: (i32, i32)) {
    // Fresh list: a Corral may have been added or removed since the page was opened.
    if let Some(st) = state_mut(hwnd) {
        if !st.page.is_editing() {
            reload_color_target(st);
        }
    }
    let (selected, targets) = {
        let Some(st) = state_mut(hwnd) else { return };
        (st.page.scope(), st.page.corrals().to_vec())
    };
    let mut entries = vec![Entry::Item {
        id: 1,
        text: crate::lang::tr("All Corrals").into(),
        checked: selected == Scope::All,
        enabled: true,
    }];
    entries.extend(targets.iter().enumerate().map(|(i, t)| Entry::Item {
        id: i + 2,
        text: if color_state::has_own_look(&t.style) { crate::trf!("{} · own look", t.title) } else { t.title.clone() },
        checked: selected == Scope::Corral(t.id),
        enabled: true,
    }));
    let Some(choice) = show_corral_menu(hwnd, &entries, anchor) else {
        return;
    };
    let Some(target) = settings::style_request::target_for_choice(choice, &targets) else {
        return;
    };
    let scope = target.map_or(Scope::All, Scope::Corral);
    // The open session (none behind a menu) commits to its own target before the scope moves.
    let closing = state_mut(hwnd).and_then(|st| st.page.set_scope(scope));
    if let Some(commit) = closing {
        send_commit(hwnd, commit);
    }
    if let Some(st) = state_mut(hwnd) {
        clamp_scroll(st, hwnd);
        sync_look_state(st);
    }
    invalidate(hwnd);
}

// ---- the Corral menu's "Colors..." command (colour-state-spec 3.1) -------------------------------

/// Show Personalization for the Corral the menu named and open its Color popover under the
/// Custom swatch. A popover that is still open is closed (committing an explicit choice) first.
fn run_pending_focus(hwnd: HWND) {
    if color_popover::is_open() {
        return;
    }
    let Some(id) = state_mut(hwnd).and_then(|st| st.pending_focus.take()) else {
        return;
    };
    // The command may arrive for a Corral created after this window opened.
    if let Some(st) = state_mut(hwnd) {
        let (globals, corrals) = read_color_data(st);
        if !st.page.is_editing() {
            st.page.reload(globals, corrals);
        }
    }
    let closing = state_mut(hwnd).and_then(|st| st.page.set_scope(Scope::Corral(id)));
    if let Some(commit) = closing {
        send_commit(hwnd, commit);
    }
    let anchor = {
        let Some(st) = state_mut(hwnd) else { return };
        if st.page.scope() != Scope::Corral(id) {
            sync_look_state(st);
            invalidate(hwnd);
            return;
        }
        st.view.page = Page::Personalization;
        st.view.scroll = 0;
        backups::collapse();
        super::camouflage_preview::leave();
        refresh_layout_flags(&st.layout_path);
        clamp_scroll(st, hwnd);
        sync_look_state(st);
        custom_swatch_anchor(st, hwnd)
    };
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
    invalidate(hwnd);
    if let Some(anchor) = anchor {
        look_action(
            hwnd,
            LookAction::Color { channel: ColorChannel::Background, choice: ColorChoice::Custom, anchor },
            anchor,
        );
    }
}

/// Bottom-left of the Background "Color" row's Custom swatch in client pixels, after scrolling the
/// row into view.
fn custom_swatch_anchor(st: &mut State, hwnd: HWND) -> Option<(i32, i32)> {
    let (w, h) = client_size(hwnd);
    for _ in 0..2 {
        let lay = super::layout_page(
            Page::Personalization,
            &display_settings(st),
            st.dpi,
            w as f32,
            h as f32,
            st.view.scroll,
        )
        .ok()?;
        let row = lay
            .sections
            .iter()
            .flat_map(|section| &section.rows)
            .find(|row| look_pages::channel(&row.row) == Some(ColorChannel::Background))?;
        let swatch = look_pages::custom_swatch(row, st.dpi).ok()??;
        let margin = sc(12.0, st.dpi) as f32;
        if swatch.top >= margin && swatch.bottom <= h as f32 - margin {
            return Some((swatch.left as i32, swatch.bottom as i32));
        }
        st.view.scroll = (st.view.scroll as f32 + swatch.top - margin).max(0.0) as i32;
        clamp_scroll(st, hwnd);
    }
    None
}

type ScopeFileStamp = (std::time::SystemTime, u64);
type ScopeLayoutStamp = (ScopeFileStamp, Option<ScopeFileStamp>);

#[derive(Default)]
struct ScopeLayoutCache {
    stamp: Option<ScopeLayoutStamp>,
    ids: std::collections::HashSet<u64>,
}

fn scope_layout_stamp(path: &Path) -> Option<ScopeLayoutStamp> {
    let stamp = |p: &Path| -> std::io::Result<ScopeFileStamp> {
        let meta = std::fs::metadata(p)?;
        Ok((meta.modified()?, meta.len()))
    };
    let primary = stamp(path).ok()?;
    // load_with_backup can use .bak even when the primary's metadata is unchanged.
    let backup = match stamp(&crate::model::backup_path(path)) {
        Ok(value) => Some(value),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return None,
    };
    Some((primary, backup))
}

impl ScopeLayoutCache {
    fn alive(&mut self, path: &Path, id: u64) -> bool {
        self.alive_with(path, id, || crate::model::load_with_backup(path).ok())
    }

    fn alive_with(&mut self, path: &Path, id: u64, load: impl FnOnce() -> Option<crate::model::Layout>) -> bool {
        let stamp = scope_layout_stamp(path);
        if stamp.is_some() && self.stamp == stamp { return self.ids.contains(&id); }
        self.stamp = None;
        let Some(layout) = load() else { return true; };
        self.ids = layout.groups.iter().map(|g| g.id).collect();
        self.stamp = stamp;
        self.ids.contains(&id)
    }
}

/// The scope's Corral was removed, or the page's data was replaced: look for it once a second.
fn check_scope_alive(hwnd: HWND) {
    let Some(st) = state_mut(hwnd) else { return };
    let Scope::Corral(id) = st.page.scope() else { return };
    let alive = st.scope_layout.alive(&st.layout_path, id);
    if !alive {
        reload_color_target(st);
        invalidate(hwnd);
    }
}

// ---------------------------------------------------------------------------------------------
// Layout backups: the window only reads the store; every change
// is a request in the settings file that the running app executes and answers.

struct Answer {
    ok: bool,
    message: String,
}

fn notify(hwnd: HWND, text: &str, _ok: bool) {
    if !unsafe { IsWindow(hwnd) }.as_bool() {
        return;
    }
    let light = state_mut(hwnd)
        .map(|s| s.theme.light)
        .unwrap_or_else(|| system_theme().light);
    crate::dialog::notice(hwnd, light, "Corral", text);
}

/// Pump pending messages; false when WM_QUIT was seen (it is re-posted for the outer loop).
fn pump_messages() -> bool {
    // SAFETY: standard non-blocking message pump on this thread.
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                PostQuitMessage(msg.wParam.0 as i32);
                return false;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}

/// The window state, or None once the window is destroyed (the pointer is null then).
fn state_mut<'a>(hwnd: HWND) -> Option<&'a mut State> {
    let ptr = state_ptr(hwnd);
    // SAFETY: non-null pointers are the live state stored by WM_NCCREATE; single threaded.
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { &mut *ptr })
    }
}

fn refresh_tiles(hwnd: HWND) {
    let Some(st) = state_mut(hwnd) else { return };
    if backups::expanded() {
        backups::set_tiles(backups::load_tiles(&st.layout_path));
        backups::set_notice(backups::load_notice(&st.layout_path));
    }
    clamp_scroll(st, hwnd);
    invalidate(hwnd);
}

fn show_desk_setups(hwnd: HWND) {
    loop {
        let (layout_path, light) = {
            let Some(st) = state_mut(hwnd) else { return };
            (st.layout_path.clone(), st.theme.light)
        };
        let bank = super::desk_setups::refresh(&layout_path);
        let Some(id) = super::desk_setups::show(hwnd, light, super::desk_setups::rows(&bank))
        else {
            break;
        };
        if let Err(message) = run_desk_request(hwnd, crate::desk_setup::Action::Forget { id }) {
            notify(hwnd, &message, false);
        }
    }
    invalidate(hwnd);
}

/// Settings > Ranges, "Edit…": the name, once there is one the apps and the shortcut (named-ranges-spec 3, 4), and
/// deleting it when it is not the only one.
fn edit_range(hwnd: HWND, number: i32, anchor: (i32, i32)) {
    use crate::desk_setup::RangeEdit;
    const NAME: usize = 1;
    const APPS: usize = 2;
    const DELETE: usize = 3;
    const SHORTCUT: usize = 100;
    let ranges = super::ranges::list().ranges;
    let label = crate::range_names::label(&ranges, number);
    let mut edit = None;
    let named = crate::range_names::name_of(&ranges, number).is_some();
    let several = super::ranges::count() > 1;
    if named || several {
        let choices = if named { super::ranges::choices(&ranges, number) } else { Vec::new() };
        let item = |id, text: &str| Entry::Item { id, text: text.into(), checked: false, enabled: true };
        let mut entries = vec![item(NAME, if named { crate::lang::tr("Rename…") } else { crate::lang::tr("Name this Range…") })];
        if named { entries.push(item(APPS, crate::lang::tr("Show when an app opens…"))); }
        if several { entries.push(item(DELETE, crate::lang::tr("Delete Range…"))); }
        if named { entries.push(Entry::Sep); }
        entries.extend(choices.iter().enumerate().map(|(i, (text, _, checked, enabled))| Entry::Item {
            id: SHORTCUT + i,
            text: text.clone(),
            checked: *checked,
            enabled: *enabled,
        }));
        match show_corral_menu(hwnd, &entries, anchor) {
            None => return,
            Some(NAME) => {}
            Some(DELETE) => {
                let Some(light) = state_mut(hwnd).map(|st| st.theme.light) else { return };
                let question = super::ranges::delete_question(&super::ranges::list(), number);
                if crate::dialog::show(hwnd, light, question).action != crate::dialog::Action::Primary { return; }
                edit = Some(RangeEdit::Delete);
            }
            Some(APPS) => {
                edit = pick_range_app(hwnd, &ranges, number, anchor);
                if edit.is_none() { return; }
            }
            Some(id) => {
                let Some((_, value, checked, _)) = id.checked_sub(SHORTCUT).and_then(|i| choices.get(i)) else { return };
                if *checked { return; }
                edit = Some(RangeEdit::Shortcut((*value != 0).then_some(*value)));
            }
        }
    }
    let edit = match edit {
        Some(edit) => edit,
        None => match ask_range_name(hwnd, &ranges, number, &label, false) {
            Some(name) => RangeEdit::Name(name),
            None => return,
        },
    };
    send_range_edit(hwnd, number, label, edit);
}

/// "Show when an app opens…": the apps of this Range to remove, open ones to add, or any program.
fn pick_range_app(hwnd: HWND, ranges: &[crate::range_names::NamedRange], number: i32, anchor: (i32, i32)) -> Option<crate::desk_setup::RangeEdit> {
    use crate::desk_setup::RangeEdit;
    const CHOOSE: usize = 1;
    const FIRST: usize = 100;
    let open = crate::app_process::open_apps(crate::range_names::app_name);
    let choices = super::ranges::app_choices(ranges, number, &open);
    let mut entries: Vec<Entry> = choices.iter().enumerate()
        .map(|(i, (text, _, checked, enabled))| Entry::Item { id: FIRST + i, text: text.clone(), checked: *checked, enabled: *enabled }).collect();
    entries.push(Entry::Item { id: CHOOSE, text: crate::lang::tr("Choose a program…").into(), checked: false, enabled: true });
    match show_corral_menu(hwnd, &entries, anchor)? {
        CHOOSE => pick_program(hwnd).map(|exe| RangeEdit::App { exe, on: true }),
        id => choices.get(id.checked_sub(FIRST)?).map(|(_, exe, on, _)| RangeEdit::App { exe: exe.clone(), on: !on }),
    }
}

/// The Windows file dialog, for programs.
fn pick_program(owner: HWND) -> Option<String> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::{Common::COMDLG_FILTERSPEC, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog.SetTitle(&crate::lang::w("Choose a program")).ok()?;
        let programs = crate::lang::w("Programs");
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: windows::core::PCWSTR(programs.as_ptr()), pszSpec: w!("*.exe") }]).ok()?;
        dialog.Show(owner).ok()?;
        let name = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path
    }
}

/// Settings > Ranges, "Add…": a Range after the last one.
fn new_range(hwnd: HWND) {
    let ranges = super::ranges::list().ranges;
    let number = super::ranges::count() as i32;
    let label = crate::range_names::label(&ranges, number);
    if let Some(name) = ask_range_name(hwnd, &ranges, number, &label, true) {
        send_range_edit(hwnd, number, label, crate::desk_setup::RangeEdit::New(name));
    }
}

fn send_range_edit(hwnd: HWND, number: i32, label: String, edit: crate::desk_setup::RangeEdit) {
    let result = run_desk_request(hwnd, crate::desk_setup::Action::EditRange { number, label, edit });
    if let Some(st) = state_mut(hwnd) {
        super::ranges::refresh(&st.layout_path);
        clamp_scroll(st, hwnd);
        invalidate(hwnd);
    }
    if let Err(message) = result {
        notify(hwnd, &message, false);
    }
}

/// The new name, checked against the names shown here; `None` = cancelled or unchanged.
fn ask_range_name(hwnd: HWND, ranges: &[crate::range_names::NamedRange], number: i32, label: &str, new: bool) -> Option<String> {
    let light = state_mut(hwnd)?.theme.light;
    let mut value = crate::range_names::name_of(ranges, number).unwrap_or_default().to_string();
    let mut error = None;
    loop {
        let answer = crate::dialog::show(hwnd, light, crate::app::range_name_spec(new, label, &value, error));
        if answer.action != crate::dialog::Action::Primary {
            return None;
        }
        value = answer.text;
        match crate::range_names::set_name(&mut ranges.to_vec(), number, &value) {
            Ok(changed) => return changed.then_some(value),
            Err(e) => error = Some(e),
        }
    }
}

/// desk-setups-spec 6: the engine is the sole writer; settings carries a nonce-checked request.
fn run_desk_request(
    hwnd: HWND,
    action: crate::desk_setup::Action,
) -> std::result::Result<(), String> {
    struct DisableOwner(HWND);
    impl Drop for DisableOwner {
        fn drop(&mut self) {
            unsafe {
                if IsWindow(self.0).as_bool() {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(self.0, true);
                }
            }
        }
    }
    let (settings_path, layout_path, nonce) = {
        let Some(st) = state_mut(hwnd) else {
            return Err(crate::lang::tr("The settings window was closed.").into());
        };
        let layout_path = st.layout_path.clone();
        let mut nonce = 0;
        save_with(st, |latest| {
            if latest.desk_setup_request.is_some() {
                return Err(std::io::Error::other(
                    crate::lang::tr("Corral is still working on the last change. Try again in a moment."),
                ));
            }
            nonce = backups::issue_nonce(
                latest.desk_setup_result.as_ref().map(|r| r.nonce),
                backups::now_ms(),
            );
            latest.desk_setup_request = Some(crate::desk_setup::Request {
                nonce,
                layout_path: crate::desk_setup::normalized_path(&layout_path),
                action,
            });
            latest.desk_setup_result = None;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
        send_look_reload(st);
        (st.path.clone(), st.layout_path.clone(), nonce)
    };
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(hwnd, false);
    }
    let _disabled = DisableOwner(hwnd);
    let started = std::time::Instant::now();
    loop {
        if !pump_messages() || !unsafe { IsWindow(hwnd) }.as_bool() {
            return Err(crate::lang::tr("The settings window was closed.").into());
        }
        let latest = settings::load_with_backup(&settings_path);
        if let Some(result) = latest
            .desk_setup_result
            .as_ref()
            .filter(|r| r.nonce == nonce)
        {
            let answer = if result.ok {
                Ok(())
            } else {
                Err(result.message.clone())
            };
            if let Some(st) = state_mut(hwnd) {
                accept_settings(st, latest);
            }
            super::desk_setups::refresh(&layout_path);
            return answer;
        }
        if started.elapsed() >= std::time::Duration::from_secs(10) {
            let mut withdrawn = false;
            let latest = write_settings_if(&settings_path, None, |latest| {
                withdrawn = latest
                    .desk_setup_request
                    .as_ref()
                    .is_some_and(|r| r.nonce == nonce);
                if withdrawn {
                    latest.desk_setup_request = None;
                }
                Ok(withdrawn)
            })
            .map_err(|e| e.to_string())?;
            if withdrawn {
                if let Some(st) = state_mut(hwnd) {
                    accept_settings(st, latest);
                }
                return Err(crate::lang::tr("Corral did not answer, so nothing was changed. Make sure Corral is running and try again.").into());
            }
            return Err(crate::lang::tr("Corral is still working on this change. Check the list again in a moment.").into());
        }
        unsafe {
            MsgWaitForMultipleObjects(None, false, 100, QS_ALLINPUT);
        }
    }
}

/// Write `action` as a request, then poll the settings file until the app answers with the same nonce
/// or [`backups::TIMEOUT_MS`] pass. The window is disabled while waiting.
fn run_request(hwnd: HWND, action: BackupAction) -> Answer {
    let gone = || Answer {
        ok: false,
        message: crate::lang::tr("The settings window was closed.").to_string(),
    };
    let (path, nonce) = {
        let Some(st) = state_mut(hwnd) else {
            return gone();
        };
        let mut nonce = 0;
        let result = save_with(st, |latest| {
            let previous = latest
                .snapshot_request
                .as_ref()
                .map(|r| r.nonce)
                .max(latest.snapshot_result.as_ref().map(|r| r.nonce));
            nonce = backups::issue_nonce(previous, backups::now_ms());
            latest.snapshot_request = Some(backups::new_request(nonce, action));
            latest.snapshot_result = None;
            Ok(())
        });
        if let Err(e) = result {
            return Answer {
                ok: false,
                message: crate::trf!("Cannot request backup action: {}", e),
            };
        }
        (st.path.clone(), nonce)
    };
    // SAFETY: plain enable call on our window.
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(hwnd, false);
    }
    let start = std::time::Instant::now();
    let answer = loop {
        // The window may be destroyed while we wait: leave on WM_QUIT or a dead window, and touch nothing.
        // SAFETY: plain window query.
        if !pump_messages() || !unsafe { IsWindow(hwnd) }.as_bool() {
            return gone();
        }
        let latest = settings::load_with_backup(&path);
        let elapsed = start.elapsed().as_millis() as u64;
        let pending = latest
            .snapshot_request
            .as_ref()
            .is_some_and(|r| r.nonce == nonce);
        match backups::poll_decision(latest.snapshot_result.as_ref(), nonce, elapsed, pending) {
            backups::Poll::Done => {
                let result = latest
                    .snapshot_result
                    .clone()
                    .expect("poll_decision saw the result");
                if let Some(st) = state_mut(hwnd) {
                    accept_settings(st, latest);
                }
                break Answer {
                    ok: result.ok,
                    message: result.message,
                };
            }
            backups::Poll::Withdraw => {
                // The app never took it: withdraw it so it cannot run later, when the app starts.
                let result = write_settings_if(&path, None, |latest| {
                    let withdrawn = latest
                        .snapshot_request
                        .as_ref()
                        .is_some_and(|r| r.nonce == nonce);
                    if withdrawn {
                        latest.snapshot_request = None;
                    }
                    Ok(withdrawn)
                });
                match result {
                    Ok(latest) => {
                        if let Some(st) = state_mut(hwnd) {
                            accept_settings(st, latest);
                        }
                    }
                    Err(e) => eprintln!("corral: cannot save settings: {e}"),
                }
                break Answer {
                    ok: false,
                    message: crate::lang::tr(backups::TIMEOUT_MESSAGE).to_string(),
                };
            }
            backups::Poll::StillWorking => {
                // The app took the request and is busy: it may still finish; do not suggest a retry.
                if let Some(st) = state_mut(hwnd) {
                    accept_settings(st, latest);
                }
                break Answer {
                    ok: true,
                    message: crate::lang::tr(backups::STILL_WORKING_MESSAGE).to_string(),
                };
            }
            backups::Poll::Pending => {
                // SAFETY: wait for input or 100 ms.
                unsafe {
                    MsgWaitForMultipleObjects(None, false, 100, QS_ALLINPUT);
                }
            }
        }
    };
    // SAFETY: re-enable before any further dialog.
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(hwnd, true);
    }
    refresh_tiles(hwnd);
    answer
}

/// Saving always asks for a name; only an accepted dialog creates the existing capture request.
fn save_backup(hwnd: HWND) {
    let (theme, dpi) = {
        let st = unsafe { &*state_ptr(hwnd) };
        (st.theme, st.dpi)
    };
    let default = backups::format_taken(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
    );
    let Some(title) = backup_dialog::name_dialog(hwnd, &theme, dpi, crate::lang::tr("Name this backup"), &default)
    else {
        return;
    };
    let answer = run_request(hwnd, BackupAction::Capture { title: Some(title) });
    notify(hwnd, &answer.message, answer.ok);
}

fn backup_more(hwnd: HWND, index: usize, anchor: (i32, i32)) {
    let Some(tile) = backups::with_view(|v| v.tiles.get(index).cloned()) else {
        return;
    };
    let (theme, dpi) = {
        let st = unsafe { &*state_ptr(hwnd) };
        (st.theme, st.dpi)
    };
    let entries: Vec<_> = backups::MENU_LABELS
        .iter()
        .enumerate()
        .map(|(i, text)| Entry::Item {
            id: i + 1,
            text: crate::lang::tr(text).into(),
            checked: false,
            enabled: true,
        })
        .collect();
    let Some(choice) = show_corral_menu(hwnd, &entries, anchor) else {
        return;
    };
    let Some(action) = backups::menu_action(choice - 1) else {
        return;
    };
    let request = match action {
        backups::MenuAction::Rename => {
            let Some(title) =
                backup_dialog::name_dialog(hwnd, &theme, dpi, crate::lang::tr("Rename backup"), &tile.title)
            else {
                return;
            };
            if title == tile.title {
                return;
            }
            Some(BackupAction::Rename {
                id: tile.id.clone(),
                title,
            })
        }
        backups::MenuAction::Update => backup_dialog::confirm_update(hwnd, &theme, &tile.title)
            .then(|| BackupAction::Recapture {
                id: tile.id.clone(),
            }),
        backups::MenuAction::Delete => backup_dialog::confirm_delete(hwnd, &theme, &tile.title)
            .then(|| BackupAction::Delete {
                id: tile.id.clone(),
            }),
    };
    if let Some(action) = request {
        let answer = run_request(hwnd, action);
        notify(hwnd, &answer.message, answer.ok);
    }
}

/// A click on a tile opens the Restore Backup dialog (Shift suppresses it).
fn open_tile(hwnd: HWND, index: usize) {
    let Some(tile) = backups::with_view(|v| v.tiles.get(index).cloned()) else {
        return;
    };
    let (theme, dpi, skip) = {
        // SAFETY: short-lived read.
        let st = unsafe { &*state_ptr(hwnd) };
        (
            st.theme,
            st.dpi,
            !backups::restore_prompt_needed(&st.settings),
        )
    };
    let outcome = if skip {
        let backup_first =
            state_mut(hwnd).is_some_and(|st| backups::remembered_backup_first(&st.settings));
        backup_dialog::RestoreOutcome {
            renamed: None,
            chosen: Some(Chosen::Restore {
                backup_first,
                never_ask: false,
            }),
        }
    } else {
        backup_dialog::restore_dialog(
            hwnd,
            &theme,
            dpi,
            &tile.title,
            &backups::format_taken(tile.created_ms),
            false,
        )
    };
    if let Some(title) = outcome.renamed {
        let answer = run_request(
            hwnd,
            BackupAction::Rename {
                id: tile.id.clone(),
                title,
            },
        );
        if !answer.ok {
            notify(hwnd, &answer.message, false);
            return;
        }
    }
    let action = match outcome.chosen {
        None => return,
        Some(Chosen::Restore {
            backup_first,
            never_ask,
        }) => {
            if never_ask {
                // SAFETY: short-lived access; saved before the request reloads the file.
                let st = unsafe { &mut *state_ptr(hwnd) };
                backups::remember_restore_choice(&mut st.settings, backup_first, never_ask);
                save(st);
            }
            BackupAction::Restore {
                id: tile.id.clone(),
                backup_first,
            }
        }
    };
    let answer = run_request(hwnd, action);
    notify(hwnd, &answer.message, answer.ok);
}

/// Tile under the cursor (client point) on the revealed Layout page.
fn tile_under(st: &State, hwnd: HWND, point: (i32, i32)) -> Option<usize> {
    if st.view.page != Page::Backups || !backups::expanded() {
        return None;
    }
    let (w, h) = client_size(hwnd);
    match hit_test(
        &display_settings(st),
        st.view.page,
        point,
        st.dpi,
        w,
        h,
        st.view.scroll,
    ) {
        Ok(Hit::BackupRestore(i) | Hit::BackupMore(i)) => Some(i),
        _ => None,
    }
}

fn create_tooltip(hwnd: HWND, instance: HINSTANCE) -> HWND {
    use windows::Win32::UI::Controls::{
        TOOLTIPS_CLASSW, TTF_IDISHWND, TTF_SUBCLASS, TTM_ADDTOOLW, TTS_ALWAYSTIP, TTS_NOPREFIX,
        TTTOOLINFOW,
    };
    // SAFETY: tooltip control owned by `hwnd`; the tool info only has to live during the add call.
    unsafe {
        let tip = CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            None,
            WINDOW_STYLE(WS_POPUP.0 | TTS_ALWAYSTIP | TTS_NOPREFIX),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            hwnd,
            HMENU::default(),
            instance,
            None,
        )
        .unwrap_or_default();
        if !tip.is_invalid() {
            let info = TTTOOLINFOW {
                cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                uFlags: TTF_IDISHWND | TTF_SUBCLASS,
                hwnd,
                uId: hwnd.0 as usize,
                lpszText: windows::core::PWSTR(-1isize as *mut u16), // LPSTR_TEXTCALLBACKW
                ..Default::default()
            };
            SendMessageW(
                tip,
                TTM_ADDTOOLW,
                WPARAM(0),
                LPARAM(&info as *const _ as isize),
            );
        }
        tip
    }
}

/// Answer to the tooltip's text request: `Taken: <date>` for the hovered tile, empty otherwise.
fn tooltip_text_for(st: &mut State, owner: HWND) -> *mut u16 {
    let mut text = backups::with_view(|v| {
        v.hover
            .and_then(|i| v.tiles.get(i))
            .map(|t| backups::tooltip_text(&backups::format_taken(t.created_ms)))
    })
    .unwrap_or_default();
    if st.view.page == Page::Backups {
        unsafe {
            let mut p = windows::Win32::Foundation::POINT::default();
            if GetCursorPos(&mut p).is_ok() {
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(owner, &mut p);
                let (w, h) = client_size(owner);
                if matches!(
                    hit_test(
                        &st.settings,
                        Page::Backups,
                        (p.x, p.y),
                        st.dpi,
                        w,
                        h,
                        st.view.scroll
                    ),
                    Ok(Hit::BackupMore(_))
                ) {
                    text = crate::lang::tr("More").into();
                }
            }
        }
    }
    if matches!(st.view.page, Page::Personalization | Page::Camouflage) {
        unsafe {
            let mut p = windows::Win32::Foundation::POINT::default();
            if GetCursorPos(&mut p).is_ok() {
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(owner, &mut p);
                let (w, h) = client_size(owner);
                text = match hit_test(
                    &display_settings(st),
                    st.view.page,
                    (p.x, p.y),
                    st.dpi,
                    w,
                    h,
                    st.view.scroll,
                ) {
                    Ok(Hit::ResetAppearance) => look_pages::reset_label(),
                    Ok(Hit::ColorTarget { .. }) => st.page.title(),
                    Ok(Hit::LookAction(LookAction::Color {
                        choice: ColorChoice::Eyedropper,
                        ..
                    })) => crate::lang::tr("Eyedropper").into(),
                    Ok(Hit::LookAction(LookAction::Color {
                        choice: ColorChoice::Custom,
                        ..
                    })) => crate::lang::tr("Custom color").into(),
                    Ok(Hit::LookAction(LookAction::Color {
                        choice: ColorChoice::Auto,
                        ..
                    })) => crate::lang::tr("Automatic text color").into(),
                    _ => String::new(),
                };
            }
        }
    }
    st.tip_text = text.encode_utf16().chain(std::iter::once(0)).collect();
    st.tip_text.as_mut_ptr()
}

// ---------------------------------------------------------------------------------------------
// Rules page

/// Corrals of the layout file for the pickers (read-only; an unreadable layout gives none).
fn load_groups(layout_path: &Path) -> Vec<GroupInfo> {
    let Ok(layout) = crate::model::load_with_backup(layout_path) else {
        return Vec::new();
    };
    layout
        .groups
        .iter()
        .map(|g| match &g.content {
            crate::model::GroupContent::Items { items } => GroupInfo {
                id: g.id as i32,
                title: g.title.clone(),
                portal: false,
                items: items.len(),
            },
            crate::model::GroupContent::Portal { .. } => GroupInfo {
                id: g.id as i32,
                title: g.title.clone(),
                portal: true,
                items: 0,
            },
            crate::model::GroupContent::Notes { .. } => GroupInfo {
                id: g.id as i32,
                title: g.title.clone(),
                portal: false,
                items: 0,
            },
        })
        .collect()
}

/// Facts about the layout's Corrals that gate rows of the Tabs and Camouflage pages (read-only).
fn refresh_layout_flags(layout_path: &Path) {
    let flags = crate::model::load_with_backup(layout_path)
        .map(|l| settings::LayoutFlags::from_groups(&l.groups))
        .unwrap_or_default();
    settings::set_layout_flags(flags);
}

thread_local! {
    /// The desktop's facts, read once when the Round-up page opens; commits only re-plan.
    static DESKTOP_FACTS: std::cell::RefCell<Option<Vec<crate::item_facts::ItemFacts>>> =
        const { std::cell::RefCell::new(None) };
}

/// Opening the Round-up page: refresh the Corrals, read the desktop's facts once, and count the
/// icons that cannot be checked.
fn enter_rules(st: &mut State) {
    st.groups = load_groups(&st.layout_path);
    let facts = crate::item_facts::desktop_facts().ok();
    DESKTOP_FACTS.with(|cache| *cache.borrow_mut() = facts);
    rules_page::set_unchecked(count_unchecked(st));
}

/// Icons today's rules cannot decide: a plan over the facts read on page entry (read-only; the
/// layout file is only read, the desktop is not read again).
fn count_unchecked(st: &State) -> usize {
    if !st.settings.round_up.has_work() {
        return 0;
    }
    let Ok(layout) = crate::model::load_with_backup(&st.layout_path) else {
        return 0;
    };
    let Some(zone) = crate::round_up_time::LocalTimeZone::capture() else {
        return 0;
    };
    let clock = crate::round_up_time::Clock::now();
    DESKTOP_FACTS.with(|cache| {
        cache.borrow().as_ref().map_or(0, |facts| {
            crate::round_up::plan(&st.settings.round_up, &layout, facts, clock, &zone, false).unchecked_count()
        })
    })
}

pub(super) enum Entry {
    Item {
        id: usize,
        text: String,
        checked: bool,
        enabled: bool,
    },
    Sep,
}

/// U4 menus reuse the destination-DPI Direct2D choices shell. No settings-state cast: owners may be dialogs.
pub(super) fn show_corral_menu(hwnd: HWND, entries: &[Entry], anchor: (i32, i32)) -> Option<usize> {
    let mut choices = Vec::new();
    let mut enabled = Vec::new();
    let mut checked = Vec::new();
    for entry in entries {
        match entry {
            Entry::Item {
                id,
                text,
                checked: mark,
                enabled: active,
            } => {
                choices.push((text.clone(), *id as i64));
                enabled.push(*active && *id != 0);
                checked.push(*mark);
            }
            Entry::Sep => {}
        }
    }
    show_choice_items(hwnd, choices, enabled, checked, anchor, system_theme()).map(|v| v as usize)
}

/// Personalization: a click on a preset tile, or (`None`) "Revert".
fn pick_look_preset(hwnd: HWND, picked: Option<usize>) {
    use crate::look_presets::LookPreset;
    let Some(st) = state_mut(hwnd) else { return };
    match picked {
        Some(index) => {
            let Some(preset) = LookPreset::ALL.get(index).filter(|p| !p.is_current(&st.settings)) else { return };
            st.previous_look_settings = Some(st.settings.clone());
            preset.apply(&mut st.settings);
        }
        None => {
            let Some(prev) = st.previous_look_settings.take() else { return };
            LookPreset::restore_fields(&mut st.settings, &prev);
        }
    }
    look_pages::set_preset_undo(st.previous_look_settings.is_some());
    flush_look_globals(st);
    reload_color_target(st);
    invalidate(hwnd);
}

/// Shortcut-arrow menu.
fn shortcut_arrows_menu(hwnd: HWND, _anchor: (i32, i32)) {
    use crate::icon_overlay::{CHOICES, Policy};
    let (raw, light) = {
        let st = unsafe { &*state_ptr(hwnd) };
        (st.settings.hide_shortcut_overlays, st.theme.light)
    };
    let mut spec = crate::dialog::DialogSpec::new(
        crate::lang::tr("Shortcut arrows"),
        crate::lang::tr("Hide the small arrow on these kinds of shortcuts inside Corrals. Icons on the desktop itself keep their arrows."),
        crate::lang::tr("Done"),
    );
    spec.secondary = None;
    spec.single_button_full_width = false;
    spec.checks = CHOICES
        .iter()
        .map(|(label, bit)| crate::dialog::Checkbox::new(*label, raw & bit != 0))
        .collect();
    crate::dialog::show_live(hwnd, light, spec, &mut |index, _checked| {
        if let Some((_, bit)) = CHOICES.get(index) {
            if let Some(st) = state_mut(hwnd) {
                st.settings.hide_shortcut_overlays =
                    Policy(st.settings.hide_shortcut_overlays).toggle(*bit).0;
                save(st);
                invalidate(hwnd);
            }
        }
    });
}

const ID_GROUP_BASE: usize = 100;

/// Corral choices of a destination menu; `current` is the checked Corral.
fn group_entries(groups: &[GroupInfo], current: Option<u64>) -> Vec<Entry> {
    let pickable = rules_page::pickable(groups);
    if pickable.is_empty() {
        let only_portals = !groups.is_empty();
        let mut v = vec![Entry::Item {
            id: 0,
            text: if only_portals {
                crate::lang::tr("Only Folder Gate groups found.")
            } else {
                crate::lang::tr("No groups found")
            }
            .into(),
            checked: false,
            enabled: false,
        }];
        if only_portals {
            v.push(Entry::Item {
                id: 0,
                text: crate::lang::tr("Create an ordinary Corral to use Round-up.").into(),
                checked: false,
                enabled: false,
            });
        }
        return v;
    }
    pickable
        .iter()
        .enumerate()
        .map(|(k, g)| Entry::Item {
            id: ID_GROUP_BASE + k,
            text: g.picker_text(),
            checked: current == Some(g.id as u64),
            enabled: true,
        })
        .collect()
}

/// Everything a handler needs from the state, taken before any nested loop starts.
fn snapshot(hwnd: HWND) -> (crate::round_up::RoundUp, Vec<GroupInfo>, Theme) {
    // SAFETY: short-lived read of the live state.
    let st = unsafe { &*state_ptr(hwnd) };
    (st.settings.round_up.clone(), st.groups.clone(), st.theme)
}

/// Change the settings, save, recount the icons that cannot be checked, and repaint.
fn commit_rules(hwnd: HWND, change: impl FnOnce(&mut Settings)) {
    // SAFETY: no nested loop is running; the state is valid.
    let st = unsafe { &mut *state_ptr(hwnd) };
    change(&mut st.settings);
    save(st);
    rules_page::set_unchecked(count_unchecked(st));
    clamp_scroll(st, hwnd);
    invalidate(hwnd);
}

fn rules_click(hwnd: HWND, point: (i32, i32)) {
    let action = {
        // SAFETY: short-lived read.
        let st = unsafe { &*state_ptr(hwnd) };
        let (w, h) = client_size(hwnd);
        rules_page::layout(&st.settings, &st.groups, st.dpi, w as f32, h as f32, st.view.scroll)
            .ok()
            .and_then(|lay| rules_page::hit(&lay, point))
    };
    let Some(action) = action else { return };
    rules_action(hwnd, action);
}

/// Ask where matching icons go: the desktop or one of the Corrals. `None` when cancelled.
fn pick_destination(
    hwnd: HWND,
    groups: &[GroupInfo],
    current: Option<&crate::round_up::Destination>,
    desktop_label: &str,
    anchor: (i32, i32),
) -> Option<crate::round_up::Destination> {
    use crate::round_up::Destination;
    let mut entries = vec![
        Entry::Item {
            id: 1,
            text: desktop_label.into(),
            checked: current == Some(&Destination::Desktop),
            enabled: true,
        },
        Entry::Sep,
    ];
    let current_id = match current {
        Some(Destination::Corral { id }) => Some(*id),
        _ => None,
    };
    entries.extend(group_entries(groups, current_id));
    match show_corral_menu(hwnd, &entries, anchor)? {
        1 => Some(Destination::Desktop),
        id if id >= ID_GROUP_BASE => rules_page::pickable(groups)
            .get(id - ID_GROUP_BASE)
            .map(|g| Destination::Corral { id: g.id as u64 }),
        _ => None,
    }
}

/// Remove a user rule, or put a built-in rule back to its default conditions.
fn remove_or_reset(hwnd: HWND, ru: &crate::round_up::RoundUp, index: usize, light: bool) {
    let Some(rule) = ru.rules.get(index) else {
        return;
    };
    let preset = rule.preset.clone();
    let reset = preset.is_some();
    if !crate::dialog::confirm(
        hwnd,
        light,
        if reset { crate::lang::tr("Reset rule?") } else { crate::lang::tr("Remove rule?") },
        if reset {
            crate::lang::tr("Reset this rule to its default conditions?")
        } else {
            crate::lang::tr("Remove this Round-up rule?")
        },
        if reset { crate::lang::tr("Reset") } else { crate::lang::tr("Remove") },
        !reset,
    ) {
        return;
    }
    commit_rules(hwnd, |s| {
        let rules = &mut s.round_up.rules;
        if index >= rules.len() {
            return;
        }
        match preset.as_deref().and_then(crate::round_up::preset_rule) {
            Some(default) => {
                let (enabled, destination) = (rules[index].enabled, rules[index].destination.clone());
                rules[index] = crate::round_up::Rule {
                    enabled,
                    destination,
                    ..default
                };
            }
            None => {
                rules.remove(index);
            }
        }
    });
}

fn rules_action(hwnd: HWND, action: Action) {
    let (ru, groups, theme) = snapshot(hwnd);
    if ru.paused_reason.is_some() {
        return;
    }
    match action {
        Action::RuleContext { index, anchor } => {
            let Some(rule) = ru.rules.get(index) else {
                return;
            };
            let item = |id: usize, text: &str, enabled: bool| Entry::Item {
                id,
                text: text.into(),
                checked: false,
                enabled,
            };
            let entries = vec![
                item(1, crate::lang::tr("Move up"), index > 0),
                item(2, crate::lang::tr("Move down"), index + 1 < ru.rules.len()),
                Entry::Sep,
                item(3, crate::lang::tr("Edit\u{2026}"), true),
                item(4, crate::lang::tr("Rename\u{2026}"), true),
                item(
                    5,
                    if rule.preset.is_none() {
                        crate::lang::tr("Delete\u{2026}")
                    } else {
                        crate::lang::tr("Reset to default\u{2026}")
                    },
                    true,
                ),
            ];
            match show_corral_menu(hwnd, &entries, anchor) {
                Some(1) => rules_action(hwnd, Action::MoveRule { index, up: true }),
                Some(2) => rules_action(hwnd, Action::MoveRule { index, up: false }),
                Some(3) => rules_action(hwnd, Action::EditRule(index)),
                Some(4) => {
                    let mut renamed = rule.clone();
                    if rules_dialog::rename_rule(hwnd, &mut renamed, &theme) {
                        commit_rules(hwnd, |s| {
                            if let Some(slot) = s.round_up.rules.get_mut(index) {
                                slot.name = renamed.name;
                            }
                        });
                    }
                }
                Some(5) => remove_or_reset(hwnd, &ru, index, theme.light),
                _ => {}
            }
        }
        Action::MoveRule { index, up } => {
            if index < ru.rules.len() {
                commit_rules(hwnd, |s| {
                    s.round_up.move_rule(index, up);
                });
            }
        }
        Action::ToggleRule(index) => {
            let Some(rule) = ru.rules.get(index) else {
                return;
            };
            if rule.enabled {
                commit_rules(hwnd, |s| s.round_up.rules[index].enabled = false);
                return;
            }
            // Switching a rule on needs a Corral that exists (or the desktop): ask first.
            let mut rule = rule.clone();
            let usable = rule.destination.is_some()
                && rules_page::destination_text(rule.destination.as_ref(), &groups) != crate::lang::tr("Corral missing");
            if !usable {
                let anchor = (nav_width(unsafe { &*state_ptr(hwnd) }.dpi) + 48, 160);
                let current = rule.destination.as_ref();
                let Some(chosen) =
                    pick_destination(hwnd, &groups, current, crate::lang::tr("Leave on the desktop"), anchor)
                else {
                    return;
                };
                rule.destination = Some(chosen);
            }
            rule.enabled = true;
            if rule.validate().is_err() {
                // Something else is incomplete: let the user finish the rule instead.
                match rules_dialog::edit_rule(hwnd, &rule, false, &groups, &ru.rules[..index], &theme) {
                    EditOutcome::Ok(edited) => {
                        rule = crate::round_up::Rule {
                            enabled: true,
                            ..edited
                        }
                    }
                    _ => return,
                }
            }
            commit_rules(hwnd, |s| s.round_up.rules[index] = rule);
        }
        Action::EditRule(index) => {
            let Some(rule) = ru.rules.get(index) else {
                return;
            };
            match rules_dialog::edit_rule(hwnd, rule, false, &groups, &ru.rules[..index], &theme) {
                EditOutcome::Ok(edited) => commit_rules(hwnd, |s| {
                    if index < s.round_up.rules.len() {
                        s.round_up.rules[index] = edited;
                    }
                }),
                EditOutcome::Delete => commit_rules(hwnd, |s| {
                    if index < s.round_up.rules.len() {
                        s.round_up.rules.remove(index);
                    }
                }),
                EditOutcome::Cancel => {}
            }
        }
        Action::RuleDest { index, anchor } => {
            let Some(rule) = ru.rules.get(index) else {
                return;
            };
            let current = rule.destination.as_ref();
            if let Some(chosen) =
                pick_destination(hwnd, &groups, current, crate::lang::tr("Leave on the desktop"), anchor)
            {
                commit_rules(hwnd, |s| s.round_up.rules[index].destination = Some(chosen));
            }
        }
        Action::DefaultDest { anchor } => {
            let current = Some(&ru.default_destination);
            if let Some(chosen) =
                pick_destination(hwnd, &groups, current, crate::lang::tr("Leave it on the desktop"), anchor)
            {
                commit_rules(hwnd, |s| s.round_up.default_destination = chosen);
            }
        }
        Action::AddRule { .. } => {
            let fresh = ru.new_user_rule();
            if let EditOutcome::Ok(rule) =
                rules_dialog::edit_rule(hwnd, &fresh, true, &groups, &ru.rules, &theme)
            {
                commit_rules(hwnd, |s| {
                    s.round_up.insert_rule(rule);
                });
            }
        }
        Action::RewriteReview(index) => {
            let Some(item) = ru.needs_review.get(index) else {
                return;
            };
            let prefill = item.prefill(ru.new_rule_id());
            // The old position, counted among the converted rules: review items are not in the
            // list, so those still waiting before this one shift its slot.
            let waiting_before = ru
                .needs_review
                .iter()
                .filter(|r| r.position < item.position)
                .count();
            let slot = item
                .position
                .saturating_sub(waiting_before)
                .min(ru.rules.len());
            if let EditOutcome::Ok(rule) =
                rules_dialog::edit_rule(hwnd, &prefill, true, &groups, &ru.rules[..slot], &theme)
            {
                commit_rules(hwnd, |s| {
                    if index < s.round_up.needs_review.len() {
                        s.round_up.needs_review.remove(index);
                    }
                    let slot = slot.min(s.round_up.rules.len());
                    s.round_up.rules.insert(slot, rule);
                });
            }
        }
        Action::DismissReview(index) => {
            if crate::dialog::confirm(
                hwnd,
                theme.light,
                crate::lang::tr("Dismiss this rule?"),
                crate::lang::tr("It will not be converted. A copy of your old settings stays next to your settings file."),
                crate::lang::tr("Dismiss"),
                true,
            ) {
                commit_rules(hwnd, |s| {
                    if index < s.round_up.needs_review.len() {
                        s.round_up.needs_review.remove(index);
                    }
                });
            }
        }
        Action::ApplyNow => {
            // The running app shows the preview; let it come to the front.
            // SAFETY: plain call, no handles involved.
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
            commit_rules(hwnd, |s| s.apply_rules_now_requested = true);
        }
        Action::Suggest => commit_rules(hwnd, |s| s.suggest_corrals = !s.suggest_corrals),
        Action::KeepApplied => commit_rules(hwnd, |s| s.always_apply_rules = !s.always_apply_rules),
    }
}

// UIA only reads owned copies, outside input/paint callbacks and their nested modal loops.
pub(super) fn displayed_caption(
    page: Page,
    caption: Option<&Caption>,
    notice: &str,
) -> Option<(String, bool)> {
    matches!(page, Page::Personalization | Page::Camouflage)
        .then(|| caption.map(|c| (c.text(), c.is_error())))
        .flatten()
        .or_else(|| (!notice.is_empty()).then(|| (notice.to_owned(), false)))
}

pub(super) fn uia_attached(hwnd: HWND) -> bool {
    !state_ptr(hwnd).is_null()
}

pub(super) fn uia_input(hwnd: HWND) -> Option<super::uia::Input> {
    let ptr = state_ptr(hwnd);
    if ptr.is_null() {
        return None;
    }
    // Caller has checked STA ownership and the UIA busy guard. No call out in this scope.
    let st = unsafe { &*ptr };
    Some(super::uia::Input {
        settings: display_settings(st),
        groups: st.groups.clone(),
        view: st.view,
        dpi: st.dpi,
        focus_index: st.focus_index,
        caption: displayed_caption(st.view.page, st.page.caption(), &st.notice).map(|c| c.0),
    })
}

pub(super) fn uia_action(
    hwnd: HWND,
    element: &super::uia::Element,
    command: super::uia::Command,
) -> windows::core::Result<()> {
    let Some(input) = uia_input(hwnd) else {
        return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
            windows::Win32::UI::Accessibility::UIA_E_ELEMENTNOTAVAILABLE as i32,
        )));
    };
    let (w, h) = client_size(hwnd);
    let targets = super::focus_targets_with(
        &input.settings,
        &input.groups,
        input.view.page,
        input.dpi,
        w,
        h,
        input.view.scroll,
    )?;
    if let Hit::Nav(page) = element.hit() {
        if page != input.view.page {
            keyboard_page(hwnd, page);
        }
        if let Some(st) = state_mut(hwnd) {
            st.focus_index = Some(0);
            st.focus_visible = true;
        }
    } else {
        let point = element.point();
        let index = targets
            .iter()
            .position(|(hit, _)| *hit == element.hit())
            .or_else(|| {
                targets.iter().position(|(_, r)| {
                    point.0 as f32 >= r.left
                        && (point.0 as f32) < r.right
                        && point.1 as f32 >= r.top
                        && (point.1 as f32) < r.bottom
                })
            });
        if let Some(st) = state_mut(hwnd) {
            st.focus_index = index;
            st.focus_visible = true;
        }
    }
    // No State reference survives SetFocus, layout, or an existing input handler.
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd);
    }
    focus_refresh(hwnd);
    let element = super::uia::refreshed(hwnd, element)?;
    super::uia::run_command(
        hwnd,
        &element,
        command,
        |key| {
            keyboard(hwnd, key);
        },
        |point| on_click(hwnd, point),
    );
    Ok(())
}

extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_GETOBJECT {
        if lparam.0 as i32 == windows::Win32::UI::Accessibility::UiaRootObjectId {
            return super::uia::get_object(hwnd, wparam, lparam);
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if msg == super::uia::WM_ACTION {
        super::uia::actions(hwnd);
        super::uia::events(hwnd);
        return LRESULT(0);
    }
    let guard = super::uia::enter();
    // These can change screen coordinates, visibility or focus without a client repaint.
    // Do not dirty the snapshot on WM_PAINT itself: UIA reads must not cause rebuilds.
    if matches!(
        msg,
        WM_WINDOWPOSCHANGED | WM_MOVE | WM_SHOWWINDOW | WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE
    ) {
        super::uia::invalidate(hwnd);
    }
    let result = window_proc_inner(hwnd, msg, wparam, lparam);
    drop(guard);
    super::uia::actions(hwnd);
    // UIA's event calls can reenter. All existing State references have ended here.
    if !matches!(
        msg,
        WM_PAINT
            | WM_NCPAINT
            | WM_ERASEBKGND
            | WM_GETTEXT
            | WM_GETTEXTLENGTH
            | WM_NCHITTEST
            | WM_SETCURSOR
            | WM_GETMINMAXINFO
            | WM_DESTROY
            | WM_NCDESTROY
            | WM_NCCREATE
    ) {
        super::uia::events(hwnd);
    }
    result
}

fn window_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        super::uia::opened();
        // SAFETY: lparam is the CREATESTRUCTW of this message; lpCreateParams is our boxed State.
        unsafe {
            let cs = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
    }
    let ptr = state_ptr(hwnd);
    if ptr.is_null() {
        // SAFETY: default processing.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    match msg {
        WM_CONTEXTMENU => {
            let st = unsafe { &*ptr };
            if st.view.page == Page::Rules {
                let (w, h) = client_size(hwnd);
                let action = if lparam.0 == -1 {
                    super::focus_targets_with(
                        &st.settings,
                        &st.groups,
                        Page::Rules,
                        st.dpi,
                        w,
                        h,
                        st.view.scroll,
                    )
                    .ok()
                    .and_then(|targets| st.focus_index.and_then(|i| targets.get(i).copied()))
                    .and_then(|(hit, r)| match hit {
                        Hit::RuleAction(
                            Action::ToggleRule(index)
                            | Action::EditRule(index)
                            | Action::RuleDest { index, .. },
                        ) => Some(Action::RuleContext {
                            index,
                            anchor: (r.left as i32, r.bottom as i32),
                        }),
                        _ => None,
                    })
                } else {
                    let mut p = windows::Win32::Foundation::POINT {
                        x: point_of(lparam).0,
                        y: point_of(lparam).1,
                    };
                    unsafe {
                        let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut p);
                    }
                    rules_page::layout(
                        &st.settings,
                        &st.groups,
                        st.dpi,
                        w as f32,
                        h as f32,
                        st.view.scroll,
                    )
                    .ok()
                    .and_then(|lay| rules_page::context_at(&lay, (p.x, p.y)))
                };
                if let Some(action) = action {
                    rules_action(hwnd, action);
                    return LRESULT(0);
                }
            }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN
            if dispatch_settings_key(msg, wparam.0, key_down(0x12)) && keyboard(hwnd, wparam.0) =>
        {
            return LRESULT(0);
        }
        settings::style_request::WM_PREVIEW_CHANGED => {
            if unsafe { (*ptr).view.page == Page::Camouflage } {
                repaint(hwnd);
            }
            return LRESULT(0);
        }
        WM_COLOR_STATUS => {
            let st = unsafe { &mut *ptr };
            // The engine tells every settings window; only the one that owns the session shows it.
            if lparam.0 != 0 && color_state::session_owner(lparam.0 as u64) != std::process::id() & 0xffff {
                return LRESULT(0);
            }
            match wparam.0 {
                status::APPLIED => st.notice.clear(),
                status::QUEUED_IN_FILE => {
                    st.notice = crate::lang::tr("Saved. Corral will show this as soon as it can.").into()
                }
                // colour-state-spec 3.4: the previous colors are back, with a caption.
                status::FILE_SAVE_FAILED | status::ENGINE_SAVE_FAILED => {
                    st.notice.clear();
                    caption_failed(st, hwnd, Caption::SaveFailed);
                }
                status::PREVIEW_ONLY => {
                    st.notice.clear();
                    caption_failed(st, hwnd, Caption::PreviewOnly);
                }
                _ => {}
            }
            invalidate(hwnd);
            return LRESULT(0);
        }
        crate::camouflage::runtime::WM_READY => {
            repaint(hwnd);
            return LRESULT(0);
        }
        WM_FOCUS_CORRAL => {
            if color_popover::is_open() {
                // The popover commits an explicit choice to its own Corral, then the focus follows.
                color_popover::request_close(false);
            } else {
                run_pending_focus(hwnd);
            }
            return LRESULT(0);
        }
        WM_RAISE_SELF => {
            unsafe {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                // an open dialog of this window, or the window itself
                let _ = SetForegroundWindow(GetLastActivePopup(hwnd));
            }
            return LRESULT(0);
        }
        WM_COPYDATA => {
            use windows::Win32::System::DataExchange::COPYDATASTRUCT;
            if lparam.0 != 0 {
                let data = unsafe { std::ptr::read_unaligned(lparam.0 as *const COPYDATASTRUCT) };
                if data.dwData == settings::style_request::RAISE_MAGIC {
                    let valid = data.cbData != 0
                        && data.cbData as usize <= settings::style_request::RELOAD_MAX_BYTES * 4
                        && !data.lpData.is_null();
                    let request = valid
                        .then(|| unsafe {
                            std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize)
                        })
                        .and_then(|bytes| settings::style_request::ReloadRequest::decode(settings::style_request::RELOAD_MAGIC, bytes).ok());
                    let st = unsafe { &*ptr };
                    return match request {
                        Some(r) if settings::style_request::same_layout(&r.layout_path, &st.layout_path) => {
                            unsafe {
                                let _ = PostMessageW(hwnd, WM_RAISE_SELF, WPARAM(0), LPARAM(0));
                            }
                            LRESULT(1)
                        }
                        Some(_) => LRESULT(0),
                        None => LRESULT(2),
                    };
                }
                if data.dwData == settings::style_request::FOCUS_MAGIC {
                    let valid = data.cbData != 0
                        && data.cbData as usize <= settings::style_request::FOCUS_MAX_BYTES * 4
                        && !data.lpData.is_null();
                    let request = valid
                        .then(|| unsafe {
                            std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize)
                        })
                        .and_then(|bytes| settings::style_request::FocusRequest::decode(data.dwData, bytes).ok());
                    let st = unsafe { &mut *ptr };
                    return match request {
                        Some(r) if settings::style_request::same_layout(&r.layout_path, &st.layout_path) => {
                            st.pending_focus = Some(r.corral);
                            unsafe {
                                let _ = PostMessageW(hwnd, WM_FOCUS_CORRAL, WPARAM(0), LPARAM(0));
                            }
                            LRESULT(1)
                        }
                        Some(_) => LRESULT(0),
                        None => LRESULT(2),
                    };
                }
            }
        }
        // A Corral's Tabs > Tab style changes this setting while the window is open: show it, and
        // keep this window's next save from putting the old style back.
        WM_ACTIVATE if wparam.0 & 0xffff != 0 => {
            if let Some(st) = state_mut(hwnd) {
                // Changed outside this window (the Corral menu, the tray icon): a later save must not undo them.
                let stored = settings::load_with_backup(&st.path);
                if refresh_visible_settings(st, &stored) {
                    invalidate(hwnd);
                }
            }
            start_pictures(hwnd);
        }
        // Corral is closed just now and this process starts it again.
        WM_CLOSE if matches!(crate::update::state(), crate::update::State::Installing(_)) => return LRESULT(0),
        super::WM_UPDATE_STATE => {
            if let Some(st) = state_mut(hwnd) {
                clamp_scroll(st, hwnd);
            }
            invalidate(hwnd);
            return LRESULT(0);
        }
        crate::app::frames::WM_FRAME if wparam.0 == PICTURES => {
            if let Some(st) = state_mut(hwnd) {
                picture_frame(hwnd, st);
            }
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == TIMER_DESK_SETUP => {
            if let Some(st) = state_mut(hwnd) {
                if st.view.page == Page::Layout && st.settings.get(Field::LayoutPreserve) == 2 {
                    let previous = super::desk_setups::status();
                    super::desk_setups::refresh(&st.layout_path);
                    if previous != super::desk_setups::status() {
                        clamp_scroll(st, hwnd);
                        invalidate(hwnd);
                    }
                }
                if st.view.page == Page::Pages && super::ranges::refresh(&st.layout_path) {
                    clamp_scroll(st, hwnd);
                    invalidate(hwnd);
                }
            }
            check_scope_alive(hwnd);
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == TIMER_LOOK => {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_LOOK);
            }
            if let Some(st) = state_mut(hwnd) {
                if st.look_pending {
                    flush_look_globals(st);
                }
            }
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == TIMER_LIVE_COLOR => {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_LIVE_COLOR);
            }
            let due = state_mut(hwnd).is_some_and(|st| {
                let now = now_ms(st);
                st.throttle.fire(now)
            });
            if due {
                send_frame(hwnd);
            }
            return LRESULT(0);
        }
        WM_KEYDOWN if wparam.0 == 0x1b => {
            let look = unsafe { (*ptr).look_drag.take() };
            if let Some((kind, _, _)) = look {
                look_pages::set_slider_pointer(None);
                if kind == SliderKind::SeeThrough {
                    // Esc: discard the draft, stored data untouched (colour-state-spec 3.4).
                    finish_session(hwnd, true);
                } else if let Some(st) = state_mut(hwnd) {
                    flush_look_globals(st);
                }
                unsafe {
                    (*ptr).pressed = false;
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                }
                invalidate(hwnd);
                return LRESULT(0);
            }
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            super::set_control_pointer(None, false);
            let st = unsafe { &mut *ptr };
            st.pressed = false;
            let look = st.look_drag.take();
            if let Some((kind, _, _)) = look {
                look_pages::set_slider_pointer(None);
                if kind == SliderKind::SeeThrough {
                    finish_session(hwnd, false);
                } else {
                    flush_look_globals(st);
                }
                invalidate(hwnd);
            }
            if msg == WM_CANCELMODE {
                unsafe {
                    if windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() == hwnd {
                        let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                    }
                }
            }
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            // SAFETY: pointer valid while the window exists.
            paint(hwnd, unsafe { &mut *ptr });
            start_pictures(hwnd);
            return LRESULT(0);
        }
        WM_SIZE => {
            // SAFETY: as above.
            clamp_scroll(unsafe { &mut *ptr }, hwnd);
            invalidate(hwnd);
            return LRESULT(0);
        }
        WM_GETMINMAXINFO => {
            // SAFETY: lparam points at a MINMAXINFO.
            unsafe {
                let dpi = GetDpiForWindow(hwnd).max(96);
                let (w, h) = outer_size(MIN_CLIENT, dpi);
                let info = &mut *(lparam.0 as *mut MINMAXINFO);
                info.ptMinTrackSize.x = w;
                info.ptMinTrackSize.y = h;
            }
            return LRESULT(0);
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            let st = unsafe { &mut *ptr };
            crate::motion::refresh_system();
            crate::render::clear_text_measurements();
            st.theme = system_theme();
            caption_theme(hwnd, &st.theme);
            st.surface = None;
            invalidate(hwnd);
            return LRESULT(0);
        }
        WM_FONTCHANGE => {
            crate::render::clear_text_measurements();
            invalidate(hwnd);
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE => {
            super::camouflage_preview::reset();
            super::sample_corral::reset();
            invalidate(hwnd);
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            super::camouflage_preview::reset();
            super::sample_corral::reset();
            // SAFETY: lparam points at the suggested RECT; state pointer valid.
            unsafe {
                let st = &mut *ptr;
                st.dpi = (wparam.0 & 0xFFFF) as u32;
                crate::app_icon::set_for_dpi(hwnd, st.dpi);
                caption_theme(hwnd, &st.theme);
                let r = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                st.surface = None;
                clamp_scroll(st, hwnd);
            }
            invalidate(hwnd);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            // SAFETY: state pointer valid; no nested calls hold references.
            let st = unsafe { &mut *ptr };
            let p = point_of(lparam);
            start_pictures(hwnd);
            if let Some((kind, left, right)) = st.look_drag {
                let value = look_pages::slider_value_at(kind, p.0, left, right);
                look_pages::set_slider_pointer(Some((kind, p.0.clamp(left, right) as f32)));
                set_look_slider(hwnd, kind, value, false);
                if let Some(st) = state_mut(hwnd) {
                    st.look_dirty = Some(kind);
                }
                invalidate_look_slider(hwnd, kind);
                return LRESULT(0);
            }
            let pointer_changed = super::set_control_pointer(Some((p.0 as f32, p.1 as f32)), st.pressed);
            if matches!(
                st.view.page,
                Page::Rules | Page::Personalization | Page::Camouflage
            ) && pointer_changed {
                repaint(hwnd);
            }
            let (w, h) = client_size(hwnd);
            let hovered = hit_test(
                &display_settings(st),
                st.view.page,
                p,
                st.dpi,
                w,
                h,
                st.view.scroll,
            )
            .unwrap_or(Hit::Nothing);
            if hovered != st.hover_hit {
                st.hover_hit = hovered;
                repaint(hwnd);
            }
            if !st.tracking {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: valid TRACKMOUSEEVENT.
                st.tracking = unsafe { TrackMouseEvent(&mut tme) }.is_ok();
            }
            let hover = super::nav_hit_test(p, st.dpi, h);
            if hover != st.view.hover {
                st.view.hover = hover;
                repaint(hwnd);
            }
            if st.view.page == Page::Backups && backups::expanded() {
                let tile = tile_under(st, hwnd, p);
                if tile != backups::with_view(|v| v.hover) {
                    backups::with_view(|v| v.hover = tile);
                    if !st.tip.is_invalid() {
                        // SAFETY: pop a visible tooltip so the next tile asks for its own text.
                        unsafe {
                            SendMessageW(
                                st.tip,
                                windows::Win32::UI::Controls::TTM_POP,
                                WPARAM(0),
                                LPARAM(0),
                            )
                        };
                    }
                    repaint(hwnd);
                }
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            let pointer_changed = super::set_control_pointer(None, false);
            // SAFETY: as above.
            let st = unsafe { &mut *ptr };
            st.tracking = false;
            // The move gate compares pointers, not pixels: repaint here, or a highlight painted before leaving stays.
            if pointer_changed && matches!(st.view.page, Page::Rules | Page::Personalization | Page::Camouflage) {
                repaint(hwnd);
            }
            if st.hover_hit != Hit::Nothing {
                st.hover_hit = Hit::Nothing;
                repaint(hwnd);
            }
            let nav_hover = st.view.hover.take().is_some();
            let tile_hover = backups::with_view(|v| v.hover.take()).is_some();
            if nav_hover
                || tile_hover
                || matches!(
                    st.view.page,
                    Page::Rules | Page::Personalization | Page::Camouflage
                )
            {
                repaint(hwnd);
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let point = point_of(lparam);
            let (w, h) = client_size(hwnd);
            if caption_contains(unsafe { &*ptr }, point, w, h) {
                return LRESULT(0);
            }
            super::set_control_pointer(Some((point.0 as f32, point.1 as f32)), true);
            invalidate(hwnd);
            super::set_focus_ring(None);
            let st = unsafe { &mut *ptr };
            st.focus_visible = false;
            let (w, h) = client_size(hwnd);
            let targets = super::focus_targets_with(
                &display_settings(st),
                &st.groups,
                st.view.page,
                st.dpi,
                w,
                h,
                st.view.scroll,
            )
            .unwrap_or_default();
            let click = point_of(lparam);
            st.focus_index = targets.iter().position(|(_, r)| {
                click.0 as f32 >= r.left
                    && (click.0 as f32) < r.right
                    && click.1 as f32 >= r.top
                    && (click.1 as f32) < r.bottom
            });
            if let Ok(Hit::LookAction(LookAction::Slider { kind, left, right })) = hit_test(
                &display_settings(st),
                st.view.page,
                point,
                st.dpi,
                w,
                h,
                st.view.scroll,
            ) {
                st.look_drag = Some((kind, left, right));
                st.pressed = true;
                look_pages::set_slider_pointer(Some((kind, point.0.clamp(left, right) as f32)));
                unsafe {
                    windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
                }
                set_look_slider(
                    hwnd,
                    kind,
                    look_pages::slider_value_at(kind, point.0, left, right),
                    false,
                );
                invalidate(hwnd);
                return LRESULT(0);
            }
            // SAFETY: as above.
            unsafe {
                (*ptr).pressed = true;
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let point = point_of(lparam);
            super::set_control_pointer(Some((point.0 as f32, point.1 as f32)), false);
            if let Some((kind, left, right)) = unsafe { (*ptr).look_drag.take() } {
                unsafe {
                    (*ptr).pressed = false;
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                }
                look_pages::set_slider_pointer(None);
                set_look_slider(
                    hwnd,
                    kind,
                    look_pages::slider_value_at(kind, point.0, left, right),
                    true,
                );
                invalidate(hwnd);
                return LRESULT(0);
            }
            // SAFETY: as above.
            let was = unsafe { std::mem::replace(&mut (*ptr).pressed, false) };
            if was {
                on_click(hwnd, point_of(lparam));
                invalidate(hwnd);
            }
            return LRESULT(0);
        }
        WM_NOTIFY => {
            // SAFETY: lparam points at an NMHDR; for TTN_GETDISPINFOW it is an NMTTDISPINFOW.
            unsafe {
                let hdr = &*(lparam.0 as *const windows::Win32::UI::Controls::NMHDR);
                if hdr.code == windows::Win32::UI::Controls::TTN_GETDISPINFOW {
                    let info = &mut *(lparam.0 as *mut windows::Win32::UI::Controls::NMTTDISPINFOW);
                    info.lpszText = windows::core::PWSTR(tooltip_text_for(&mut *ptr, hwnd));
                    return LRESULT(0);
                }
            }
        }
        WM_MOUSEWHEEL => {
            // SAFETY: as above.
            let st = unsafe { &mut *ptr };
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let step =
                (delta as f32 / 120.0 * WHEEL_STEP_DIP * st.dpi as f32 / 96.0).round() as i32;
            let before = st.view.scroll;
            st.view.scroll -= step;
            clamp_scroll(st, hwnd);
            if st.view.scroll != before {
                invalidate(hwnd);
            }
            return LRESULT(0);
        }
        WM_DESTROY => {
            super::uia::destroy(hwnd);
            crate::app::frames::stop(hwnd, PICTURES);
            if let Some(st) = state_mut(hwnd) {
                if st.look_pending {
                    flush_look_globals(st);
                }
            }
            unsafe {
                let _ = KillTimer(hwnd, TIMER_LOOK);
            }
            super::camouflage_preview::reset();
            super::sample_corral::reset();
            crate::tint::set_notify_window(0);
            // SAFETY: ends the message loop.
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            super::uia::destroy(hwnd);
            // SAFETY: reclaim the box leaked in `run_settings_window`; the pointer is cleared first.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        _ => {}
    }
    // SAFETY: default processing.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// The colour page at start: shared values from the settings, Corrals from the layout, scope
/// All Corrals until the Corral menu names one.
fn initial_page(settings: &Settings, layout_path: &Path) -> ColorPage {
    let mut corrals = settings::style_request::targets(layout_path).unwrap_or_default();
    for corral in &mut corrals {
        corral.style.migrate_tint_source(settings.color, settings.desktop_tint_icons_color);
    }
    let seed = color_state::session_seed(std::process::id(), backups::now_ms());
    ColorPage::new(color_state::Globals::from_settings(settings), corrals, Scope::All, seed)
}

/// Open the settings window and run its message loop until it is closed. Returns the exit code.
pub fn run_settings_window(
    settings_path: &Path,
    layout_path: &Path,
    start_page: Option<Page>,
) -> i32 {
    // SAFETY: standard window class registration / creation on this thread.
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        );
        let instance: HINSTANCE = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default();
        let (icon, icon_small) = crate::app_icon::class_icons();
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hIcon: icon,
            hIconSm: icon_small,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: w!("CorralSettings"),
            ..Default::default()
        };
        RegisterClassExW(&class);

        let dpi = GetDpiForSystem().max(96);
        crate::autostart::refresh();
        let loaded = settings::load_with_backup(settings_path);
        crate::lang::init(loaded.language);
        let page = initial_page(&loaded, layout_path);
        let state = Box::new(State {
            base: loaded.clone(),
            settings: loaded,
            path: settings_path.to_path_buf(),
            layout_path: layout_path.to_path_buf(),
            scope_layout: ScopeLayoutCache::default(),
            groups: Vec::new(),
            view: View {
                page: start_page.unwrap_or(Page::Welcome),
                hover: None,
                scroll: 0,
            },
            dpi,
            theme: system_theme(),
            surface: None,
            caption_visible: false,
            picture_at: 0.0,
            look_drag: None,
            look_dirty: None,
            look_last_send: None,
            look_pending: false,
            pressed: false,
            focus_index: Some(0),
            focus_visible: false,
            hover_hit: Hit::Nothing,
            page,
            throttle: Throttle::new(LIVE_INTERVAL.as_millis() as u64),
            clock: std::time::Instant::now(),
            framed: None,
            pending_focus: None,
            sender: None,
            notice: String::new(),
            tracking: false,
            tip: HWND::default(),
            tip_text: vec![0],
            previous_look_settings: None,
        });
        let raw = Box::into_raw(state);
        // Only a settings process started by the Corral menu's "Colors..." command receives this
        // target (colour-state-spec 3.1); a missing or deleted Corral is ignored when it runs.
        let menu_target = std::env::var("CORRAL_SETTINGS_COLOR_TARGET")
            .ok()
            .and_then(|target| target.parse::<u64>().ok());
        sync_look_state(&*raw);
        super::camouflage_preview::reset();
        super::sample_corral::reset();
        if (*raw).view.page == Page::Camouflage {
            super::camouflage_preview::enter();
        }
        crate::menu_theme::apply();
        if (*raw).view.page == Page::Rules {
            enter_rules(&mut *raw);
        }
        if matches!(
            (*raw).view.page,
            Page::Tabs | Page::Camouflage | Page::Personalization
        ) {
            refresh_layout_flags(&(*raw).layout_path);
        }
        let (ow, oh) = outer_size(INITIAL_CLIENT, dpi);
        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("CorralSettings"),
            &crate::lang::w("Corral Settings"),
            STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            ow,
            oh,
            HWND::default(),
            HMENU::default(),
            instance,
            Some(raw as *const std::ffi::c_void),
        ) {
            Ok(h) => h,
            Err(e) => {
                super::camouflage_preview::reset();
                super::sample_corral::reset();
                eprintln!("corral: settings window: {e}");
                drop(Box::from_raw(raw));
                return 1;
            }
        };
        // Real DPI of the monitor the window landed on: resize and centre on the primary screen.
        let wdpi = GetDpiForWindow(hwnd).max(96);
        (*raw).dpi = wdpi;
        crate::app_icon::set_for_dpi(hwnd, wdpi);
        let work = monitor_work(hwnd);
        let (x, y, ow, oh) = opening_bounds(
            (work.left, work.top, work.right, work.bottom),
            outer_size(INITIAL_CLIENT, wdpi),
        );
        let _ = SetWindowPos(hwnd, None, x, y, ow, oh, SWP_NOZORDER | SWP_NOACTIVATE);
        // wallpaper-blur-spec 6: the engine asks for a repaint when the preview picture is ready.
        crate::tint::set_notify_window(hwnd.0 as isize);
        crate::motion::refresh_system();
        caption_theme(hwnd, &(*raw).theme);
        if (*raw).view.page == Page::Backups {
            backups::expand(backups::load_tiles(&(*raw).layout_path));
            backups::set_notice(backups::load_notice(&(*raw).layout_path));
        }
        if (*raw).view.page == Page::Layout && (*raw).settings.get(Field::LayoutPreserve) == 2 {
            super::desk_setups::refresh(&(*raw).layout_path);
        }
        if (*raw).view.page == Page::Pages {
            super::ranges::refresh(&(*raw).layout_path);
        }
        SetTimer(hwnd, TIMER_DESK_SETUP, 1000, None);
        (*raw).tip = create_tooltip(hwnd, instance);
        let _ = ShowWindow(hwnd, SW_SHOW);
        if let Some(corral) = menu_target {
            // Runs inside the message loop, once the window is up.
            (*raw).pending_focus = Some(corral);
            let _ = PostMessageW(hwnd, WM_FOCUS_CORRAL, WPARAM(0), LPARAM(0));
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            super::uia::disconnect_retired();
        }
        super::uia::disconnect_retired();
        crate::render::release_factories();
        0
    }
}

#[cfg(test)]
mod scope_layout_cache_tests {
    use super::*;
    use std::cell::Cell;

    fn scratch(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join("corral-perf-scope")
            .join(format!("{tag}-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&root).unwrap();
        root.join("layout.json")
    }

    fn layout_bytes(id: u64) -> Vec<u8> {
        let mut layout = crate::model::Layout::new();
        layout.add_group("Scope".into(), "m".into(), crate::geometry::Rect::new(0, 0, 100, 100), crate::model::GroupContent::Items { items: vec![] });
        layout.groups[0].id = id;
        serde_json::to_vec(&layout).unwrap()
    }

    fn alive(cache: &mut ScopeLayoutCache, path: &Path, id: u64, reads: &Cell<usize>) -> bool {
        cache.alive_with(path, id, || {
            reads.set(reads.get() + 1);
            crate::model::load_with_backup(path).ok()
        })
    }

    #[test]
    fn unchanged_scope_reuses_ids_and_either_metadata_field_invalidates() {
        let path = scratch("metadata");
        std::fs::write(&path, layout_bytes(1)).unwrap();
        let time = std::fs::metadata(&path).unwrap().modified().unwrap();
        let mut cache = ScopeLayoutCache::default();
        let reads = Cell::new(0);
        assert!(alive(&mut cache, &path, 1, &reads));
        assert!(!alive(&mut cache, &path, 2, &reads));
        assert_eq!(reads.get(), 1, "scope changes can use the same parsed IDs");

        // Same timestamp, different length.
        std::fs::write(&path, layout_bytes(22)).unwrap();
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
        assert!(!alive(&mut cache, &path, 1, &reads));
        assert!(alive(&mut cache, &path, 22, &reads));
        assert_eq!(reads.get(), 2);

        // Same length, different timestamp.
        std::fs::write(&path, layout_bytes(33)).unwrap();
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(time + std::time::Duration::from_secs(2)).unwrap();
        assert!(!alive(&mut cache, &path, 22, &reads));
        assert!(alive(&mut cache, &path, 33, &reads));
        assert_eq!(reads.get(), 3);
    }

    #[test]
    fn fallback_backup_changes_invalidate_an_unchanged_broken_primary() {
        let path = scratch("fallback");
        let backup = crate::model::backup_path(&path);
        std::fs::write(&path, b"broken").unwrap();
        std::fs::write(&backup, layout_bytes(1)).unwrap();
        let mut cache = ScopeLayoutCache::default();
        let reads = Cell::new(0);
        assert!(alive(&mut cache, &path, 1, &reads));
        assert!(alive(&mut cache, &path, 1, &reads));
        assert_eq!(reads.get(), 1);
        std::fs::write(&backup, layout_bytes(22)).unwrap();
        assert!(!alive(&mut cache, &path, 1, &reads));
        assert_eq!(reads.get(), 2);
        std::fs::write(&backup, b"broken too").unwrap();
        assert!(alive(&mut cache, &path, 1, &reads), "failed load keeps the scope alive");
        assert!(alive(&mut cache, &path, 1, &reads));
        assert_eq!(reads.get(), 4, "parse failures must be retried");
    }

    #[test]
    fn missing_or_unreadable_layout_keeps_the_scope_alive_and_retries() {
        let path = scratch("missing");
        let mut cache = ScopeLayoutCache::default();
        let reads = Cell::new(0);
        assert!(alive(&mut cache, &path, 1, &reads));
        assert!(alive(&mut cache, &path, 1, &reads));
        assert_eq!(reads.get(), 2);
        std::fs::create_dir(&path).unwrap();
        assert!(alive(&mut cache, &path, 1, &reads));
        assert!(alive(&mut cache, &path, 1, &reads));
        assert_eq!(reads.get(), 4);
    }
}

#[cfg(test)]
mod q33e_tests {
    use super::*;

    struct MergeTestDir(PathBuf);

    impl Drop for MergeTestDir {
        fn drop(&mut self) {
            let dir = self.0.canonicalize().unwrap();
            let temp = std::env::temp_dir().canonicalize().unwrap();
            assert_eq!(dir.parent(), Some(temp.as_path()));
            assert!(
                dir.file_name().unwrap().to_string_lossy().starts_with("corral-settings-merge-")
            );
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    fn merge_test_state() -> (State, MergeTestDir) {
        let dir = std::env::temp_dir().join(format!(
            "corral-settings-merge-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let settings = Settings::default();
        let state = State {
            base: settings.clone(),
            scope_layout: ScopeLayoutCache::default(),
            page: ColorPage::new(
                color_state::Globals::from_settings(&settings),
                vec![],
                Scope::All,
                1,
            ),
            settings,
            path: dir.join("settings.json"),
            layout_path: dir.join("layout.json"),
            groups: vec![],
            view: View {
                page: Page::Welcome,
                hover: None,
                scroll: 0,
            },
            dpi: 96,
            theme: Theme::light(),
            surface: None,
            caption_visible: false,
            picture_at: 0.0,
            look_drag: None,
            look_dirty: None,
            look_last_send: None,
            look_pending: false,
            pressed: false,
            focus_index: None,
            focus_visible: false,
            hover_hit: Hit::Nothing,
            throttle: Throttle::new(16),
            clock: std::time::Instant::now(),
            framed: None,
            pending_focus: None,
            sender: None,
            notice: String::new(),
            tracking: false,
            tip: HWND::default(),
            tip_text: vec![0],
            previous_look_settings: None,
        };
        (state, MergeTestDir(dir))
    }

    fn known_window_settings() -> Settings {
        let mut settings = Settings {
            color: 0x123456,
            text_color: 0xabcdef,
            ..Settings::default()
        };
        settings.round_up.rules[0].name = "Window rule".into();
        settings.tips.insert("window-tip".into(), 17);
        settings
    }

    #[test]
    fn settings_write_both_corrupt_keeps_window_values_plus_edit() {
        let (st, _dir) = merge_test_state();
        let base = known_window_settings();
        let edited = Settings {
            snap_padding: 6,
            ..base.clone()
        };
        std::fs::write(&st.path, "corrupt main").unwrap();
        std::fs::write(crate::model::backup_path(&st.path), "corrupt backup").unwrap();

        let updated = write_settings_if(&st.path, Some((&base, &edited)), |_| Ok(true)).unwrap();

        assert_eq!(updated, edited);
        assert_eq!(settings::load_file(&st.path).unwrap(), edited);
    }

    #[test]
    fn settings_write_corrupt_main_merges_good_backup() {
        let (st, _dir) = merge_test_state();
        let base = known_window_settings();
        let edited = Settings {
            snap_padding: 6,
            ..base.clone()
        };
        let mut latest = base.clone();
        latest.color = 0x654321;
        latest.round_up.rules[0].name = "Backup rule".into();
        latest.tips.insert("backup-tip".into(), 23);
        std::fs::write(&st.path, "corrupt main").unwrap();
        std::fs::write(
            crate::model::backup_path(&st.path),
            settings::round_up_store::encode(&latest).unwrap(),
        )
        .unwrap();

        let updated = write_settings_if(&st.path, Some((&base, &edited)), |_| Ok(true)).unwrap();

        latest.snap_padding = edited.snap_padding;
        assert_eq!(updated, latest);
        assert_eq!(settings::load_file(&st.path).unwrap(), latest);
    }

    #[test]
    fn settings_write_first_run_without_main_or_backup() {
        let (mut st, _dir) = merge_test_state();
        assert!(!st.path.exists());
        assert!(!crate::model::backup_path(&st.path).exists());
        st.settings.snap_padding = 6;

        let updated = write_settings_if(
            &st.path,
            Some((&st.base, &st.settings)),
            |_| Ok(true),
        )
        .unwrap();

        assert_eq!(updated, st.settings);
        assert_eq!(settings::load_file(&st.path).unwrap(), st.settings);
        assert!(!crate::model::backup_path(&st.path).exists());
    }

    #[test]
    fn settings_save_advances_base_and_preserves_engine_write_between_saves() {
        let (mut st, _dir) = merge_test_state();
        settings::save(&st.path, &st.settings).unwrap();
        st.settings.snap_padding = 6;
        save_with(&mut st, |_| Ok(())).unwrap();
        assert_eq!(st.base, st.settings);
        assert_eq!(st.base.snap_padding, 6);

        let mut engine = settings::load_with_backup(&st.path);
        engine.snap_padding = 12;
        engine.quick_hide_active = !engine.quick_hide_active;
        settings::save(&st.path, &engine).unwrap();
        st.settings.show_in_taskbar = !st.settings.show_in_taskbar;
        let taskbar = st.settings.show_in_taskbar;
        save_with(&mut st, |_| Ok(())).unwrap();
        let disk = settings::load_with_backup(&st.path);
        assert_eq!(
            disk.snap_padding, 12,
            "first edit must not be applied again"
        );
        assert_eq!(disk.quick_hide_active, engine.quick_hide_active);
        assert_eq!(disk.show_in_taskbar, taskbar);
        assert_eq!(st.settings, disk);
        assert_eq!(st.base, disk);
        let backup = st.path.with_extension("json.bak");
        assert_eq!(settings::load_with_backup(&backup), engine);
    }

    #[test]
    fn settings_failed_save_retains_base_and_edits_for_retry() {
        let (mut st, _dir) = merge_test_state();
        let base = st.base.clone();
        st.settings.snap_padding = 6;
        // A directory at the temporary file name causes a deterministic write failure.
        std::fs::create_dir(st.path.with_extension("json.tmp")).unwrap();
        assert!(save_with(&mut st, |_| Ok(())).is_err());
        assert_eq!(st.base, base);
        assert_eq!(st.settings.snap_padding, 6);
    }

    #[test]
    fn settings_activation_refresh_does_not_become_an_edit_on_next_save() {
        let (mut st, _dir) = merge_test_state();
        let mut engine = st.settings.clone();
        engine.tabs_style = 3;
        engine.disabled = !st.settings.disabled;
        assert!(refresh_visible_settings(&mut st, &engine));
        assert_eq!(st.base.tabs_style, 3);
        assert_eq!(st.base.disabled, engine.disabled);
        engine.tabs_style = 2;
        engine.disabled = !engine.disabled;
        settings::save(&st.path, &engine).unwrap();
        st.settings.snap_padding = 6;
        save_with(&mut st, |_| Ok(())).unwrap();
        assert_eq!(st.settings.tabs_style, 2);
        assert_eq!(st.settings.disabled, engine.disabled);
        assert_eq!(st.settings.snap_padding, 6);
    }

    #[test]
    fn settings_save_refreshes_stored_colours_without_ending_the_open_draft() {
        let (mut st, _dir) = merge_test_state();
        st.page.begin(ColorField::Background);
        st.page.slide(0x123456);
        let session = st.page.session().unwrap().clone();
        let mut engine = st.settings.clone();
        engine.text_color = 0x345678;
        settings::save(&st.path, &engine).unwrap();
        st.settings.snap_padding = 6;
        save_with(&mut st, |_| Ok(())).unwrap();
        assert_eq!(st.page.session().unwrap(), &session);
        assert_eq!(st.page.effective().color, 0x123456);
        assert_eq!(st.page.globals().text_color, 0x345678);
        assert_eq!(st.settings.text_color, 0x345678);
        st.page.end(true);
        assert_eq!(st.page.globals(), &color_state::Globals::from_settings(&st.settings));
    }

    #[test]
    fn settings_protocol_writer_preserves_edits_and_withdrawal_does_not_erase_new_slot() {
        let (mut st, _dir) = merge_test_state();
        settings::save(&st.path, &st.settings).unwrap();
        let mut engine = st.settings.clone();
        engine.quick_hide_active = !engine.quick_hide_active;
        settings::save(&st.path, &engine).unwrap();
        st.settings.snap_padding = 6;
        save_with(&mut st, |latest| {
            latest.desk_setup_request = Some(crate::desk_setup::Request {
                nonce: 22,
                layout_path: "qa.json".into(),
                action: crate::desk_setup::Action::SwapMonitors,
            });
            Ok(())
        })
        .unwrap();
        assert_eq!(st.base, st.settings);
        assert_eq!(st.settings.quick_hide_active, engine.quick_hide_active);
        assert_eq!(st.settings.snap_padding, 6);
        let before = std::fs::read(&st.path).unwrap();
        let backup = st.path.with_extension("json.bak");
        let before_backup = std::fs::read(&backup).unwrap();
        write_settings_if(&st.path, None, |latest| {
            let owned = latest
                .desk_setup_request
                .as_ref()
                .is_some_and(|r| r.nonce == 21);
            if owned {
                latest.desk_setup_request = None;
            }
            Ok(owned)
        })
        .unwrap();
        assert_eq!(std::fs::read(&st.path).unwrap(), before);
        assert_eq!(std::fs::read(&backup).unwrap(), before_backup);
    }

    #[test]
    fn u1_fix_native_alt_down_is_routed_without_stealing_system_shortcuts() {
        assert!(dispatch_settings_key(WM_SYSKEYDOWN, 0x28, true));
        assert!(dispatch_settings_key(WM_KEYDOWN, 0x28, false));
        assert!(!dispatch_settings_key(WM_SYSKEYDOWN, 0x28, false));
        assert!(!dispatch_settings_key(WM_SYSKEYDOWN, 0x73, true)); // Alt+F4
        assert!(!dispatch_settings_key(WM_SYSKEYDOWN, 0x20, true)); // Alt+Space
        assert!(!dispatch_settings_key(WM_KEYUP, 0x28, true));
        for hit in [
            Hit::Nav(Page::Welcome),
            Hit::Spacing,
            Hit::Toggle(Field::RollupEnabled),
            Hit::FoldMode(0),
        ] {
            assert!(
                !focused_key_allowed(hit, 0x28, true),
                "Alt+Down changed {hit:?}"
            );
            assert!(
                focused_key_allowed(hit, 0x28, false),
                "ordinary Down stopped working"
            );
        }
        assert!(focused_key_allowed(
            Hit::Combo {
                field: Field::CreateCorralMode,
                rect: (0, 0, 220, 32)
            },
            0x28,
            true
        ));
    }

    #[test]
    fn u1_fix_production_focus_reveal_returns_master_to_top() {
        let settings = Settings::default();
        for dpi in [96, 120, 144, 240] {
            let (w, h, scroll) = (sc(760.0, dpi), sc(520.0, dpi), sc(200.0, dpi));
            let targets =
                super::super::focus_targets_with(&settings, &[], Page::Rollup, dpi, w, h, scroll).unwrap();
            let (hit, r) = targets
                .iter()
                .find(|(hit, _)| *hit == Hit::Toggle(Field::RollupEnabled))
                .copied()
                .unwrap();
            assert_eq!(
                focused_scroll(Page::Rollup, hit, r, dpi, h, scroll, sc(600.0, dpi)),
                0
            );
            let (nav, r) = targets[0];
            assert_eq!(
                focused_scroll(Page::Rollup, nav, r, dpi, h, scroll, sc(600.0, dpi)),
                scroll
            );
            let bottom = RectF::new(0.0, sc(500.0, dpi) as f32, 40.0, sc(532.0, dpi) as f32);
            assert_eq!(
                focused_scroll(
                    Page::Rollup,
                    Hit::Spacing,
                    bottom,
                    dpi,
                    h,
                    scroll,
                    sc(600.0, dpi)
                ),
                sc(228.0, dpi)
            );
        }
    }

    #[test]
    fn opening_size_uses_work_area_and_small_monitors_remain_bounded() {
        assert_eq!(
            opening_bounds((0, 0, 1920, 1040), (1000, 760)),
            (460, 140, 1000, 760)
        );
        for work in [
            (0, 0, 1366, 728),
            (1920, 0, 3286, 728),
            (-1280, -100, 0, 620),
        ] {
            let (x, y, w, h) = opening_bounds(work, (2500, 1900));
            assert!(x >= work.0 && y >= work.1 && x + w <= work.2 && y + h <= work.3);
            assert!(w as f32 <= (work.2 - work.0) as f32 * 0.9);
            assert!(h as f32 <= (work.3 - work.1) as f32 * 0.9);
        }
    }
    #[test]
    fn choice_popup_uses_its_own_monitor_dpi_and_clamps_both_axes() {
        for dpi in [96, 120, 144, 240] {
            let work = RECT {
                left: -1920,
                top: 50,
                right: 0,
                bottom: 1490,
            };
            let (x, y, w, h) = popup_geometry((-20, 1470), work, dpi, 220.0, 6);
            assert_eq!(w, sc(220.0, dpi));
            assert_eq!(h, sc(212.0, dpi));
            assert!(x >= work.left && y >= work.top && x + w <= work.right && y + h <= work.bottom);
        }
    }
    #[test]
    fn sender_coalesces_previews_but_keeps_final_before_next_gesture() {
        use settings::style_request::{ColorPatch, LiveRequest};
        let mut queue = SenderQueue::default();
        let patch = |color| ColorPatch { color: Some(color), ..Default::default() };
        let mut request = LiveRequest::new("QA/layout.json".into(), None, 1, patch(1), false);
        queue.submit(request.clone());
        request.patch = patch(123);
        queue.submit(request.clone());
        assert_eq!(queue.requests.len(), 1);
        request.persist = true;
        queue.submit(request.clone());
        request.persist = false;
        request.patch = patch(456);
        queue.submit(request);
        assert_eq!(queue.requests.len(), 3, "a frame never overwrites a commit that went before it");
        assert!(queue.requests[1].persist);
        assert_eq!(queue.requests[1].patch.color, Some(123));
        assert_eq!(queue.requests[2].patch.color, Some(456));
        // a cancel is a barrier too
        queue.submit(LiveRequest::cancel("QA/layout.json".into(), None, 1));
        assert!(queue.requests.back().unwrap().cancel);
    }
    #[test]
    fn a_failed_commit_puts_the_stored_shared_colours_back_before_anything_saves_them() {
        // `send_commit` copies the page's shared colours into the window's settings at once.
        let stored = Settings::default();
        let mut window = stored.clone();
        window.snap_padding = 33; // an unrelated, already saved page value
        let failed = ColorEdit::Background(0x123456).patch(&color_state::effective_of(&window, &Default::default()));
        failed.apply_to_settings(&mut window);
        assert_eq!(window.color, 0x123456);
        restore_shared_colors(&mut window, &stored);
        assert_eq!(window.color, stored.color, "a later unrelated save cannot persist the failed colour");
        assert_eq!(window.snap_padding, 33, "other settings stay");
    }
    #[test]
    fn sender_merges_the_fields_of_one_session_and_keeps_sessions_apart() {
        use settings::style_request::{ColorPatch, LiveRequest};
        let mut queue = SenderQueue::default();
        queue.submit(LiveRequest::new(
            "QA/layout.json".into(), None, 1,
            ColorPatch { color: Some(99), ..Default::default() }, false));
        queue.submit(LiveRequest::new(
            "QA/layout.json".into(), None, 1,
            ColorPatch { transparency_factor: Some(800), ..Default::default() }, false));
        assert_eq!(queue.requests.len(), 1);
        let patch = &queue.requests[0].patch;
        assert_eq!((patch.color, patch.transparency_factor, patch.tint_icons), (Some(99), Some(800), None));
        queue.submit(LiveRequest::new(
            "QA/layout.json".into(), None, 2,
            ColorPatch { color: Some(5), ..Default::default() }, false));
        assert_eq!(queue.requests.len(), 2, "another session starts its own overlay");
    }
}

#[cfg(test)]
mod u4_integrated_menu_tests {
    use super::*;
    #[test]
    fn popup_keyboard_skips_disabled_rows_and_keeps_boundaries() {
        let enabled = [false, true, false, true, false];
        assert_eq!(popup_next_enabled(&enabled, 1, true), 3);
        assert_eq!(popup_next_enabled(&enabled, 3, true), 3);
        assert_eq!(popup_next_enabled(&enabled, 3, false), 1);
        assert_eq!(popup_next_enabled(&enabled, 1, false), 1);
    }
    #[test]
    fn popup_mouse_matches_drawn_rows_at_fractional_dpi_and_clipping() {
        for dpi in [96, 120, 144, 240] {
            let enabled = vec![true; 30];
            let (w, h) = (sc(250.0, dpi), sc(8.0 + 20.0 * 34.0, dpi));
            for first in [0, 5] {
                for i in first..first + 20 {
                    let r = popup_row_rect(i, first, dpi, w, h).unwrap();
                    for y in [r.top as i32, r.bottom as i32 - 1] {
                        assert_eq!(popup_row_at(&enabled, first, dpi, (20, y), w, h), Some(i));
                    }
                    assert_eq!(
                        popup_row_at(&enabled, first, dpi, (20, r.bottom as i32), w, h),
                        None
                    );
                }
                assert!(popup_row_rect(first + 20, first, dpi, w, h).is_none());
                assert_eq!(popup_row_at(&enabled, first, dpi, (20, h), w, h), None);
                assert_eq!(popup_row_at(&enabled, first, dpi, (0, 20), w, h), None);
            }
        }
    }
    #[test]
    fn u4_menu_and_disable_prompt_goldens() -> windows::core::Result<()> {
        let dir =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/qa/settings-redesign/u4");
        std::fs::create_dir_all(&dir).unwrap();
        for light in [true, false] {
            for dpi in [96, 120, 144, 240] {
                let theme = if light { Theme::light() } else { Theme::dark() };
                for (name, labels) in [
                    (
                        "backup-more-menu",
                        vec!["Rename", "Update to current layout", "Delete"],
                    ),
                    ("rule-context-menu", vec!["Edit…", "Rename…", "Delete…"]),
                ] {
                    let state = ChoicePopup {
                        labels: labels.into_iter().map(str::to_owned).collect(),
                        values: vec![1, 2, 3],
                        enabled: vec![true; 3],
                        checked: vec![false; 3],
                        width_dip: 250.0,
                        keyboard_visible: false,
                        selected: 1,
                        hover: Some(1),
                        result: None,
                        done: false,
                        dpi,
                        theme,
                        surface: None,
                        search: String::new(),
                        last_key: None,
                        first: 0,
                    };
                    let (w, h) = (sc(250.0, dpi), sc(110.0, dpi));
                    let mut surface = Surface::new(w as u32, h as u32)?;
                    surface.draw(|ctx| draw_choice_popup(ctx, &state, w, h))?;
                    surface.save_png(&dir.join(format!(
                        "{name}-{}-{dpi}.png",
                        if light { "light" } else { "dark" }
                    )))?;
                }
                for (name, spec) in [
                    ("turn-off-corral", disable_corral_spec()),
                    ("update", update_spec("v0.10.0-alpha")),
                    ("spacing", spacing_spec(8)),
                ] {
                    let lay = crate::dialog::layout(&spec, spec.width);
                    let mut surface =
                        Surface::new(sc(lay.width, dpi) as u32, sc(lay.height, dpi) as u32)?;
                    surface.draw(|ctx| crate::dialog::draw_contents(ctx, &spec, &crate::dialog::layout(&spec, (&spec).width), crate::dialog::layout(&spec, (&spec).width).height, 0., None, false, None, None, dpi, &crate::settings_ui::kit::theme::Theme::new(light), true))?;
                    surface.save_png(&dir.join(format!(
                        "{name}-{}-{dpi}.png",
                        if light { "light" } else { "dark" }
                    )))?;
                }
            }
        }
        Ok(())
    }
}
