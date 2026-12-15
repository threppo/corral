//! Live inline search bar and Smart Gate filter bar pinned at the top of a Corral or Folder Gate.
//!
//! Pure Direct2D rendering inside the group's own layered surface — no Win32 `EDIT` popup child, so
//! it works identically in preview mode, desktop mode, Glance mode, and 96–240+ DPI without focus
//! flicker or z-order fights. Transient only: never written to `layout.json` and never moves files.

use super::selection::ItemKey;
use super::{App, Drag};
use crate::geometry::{Rect, to_px};
use crate::model::{GroupContent, RollState};
use crate::render::{Align, Ctx, RectF, Rgba, TextStyle, measure_text};
use crate::shell;
use crate::style;
use std::collections::HashMap;
use windows::Win32::Foundation::LRESULT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_BACK, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LMENU, VK_RETURN, VK_RMENU, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IDC_HAND, IDC_IBEAM, LoadCursorW, SetCursor, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR,
};

pub(super) const BAR_HEIGHT_DIP: i32 = 28;
const MAX_QUERY_CHARS: usize = 128;

/// Transient per-group inline search state (never persisted).
#[derive(Default)]
pub(super) struct State {
    queries: HashMap<u64, String>,
    focused: Option<u64>,
    high_surrogate: Option<u16>,
}

impl State {
    pub fn is_open(&self, id: u64) -> bool {
        self.queries.contains_key(&id)
    }

    pub fn is_focused(&self, id: u64) -> bool {
        self.focused == Some(id) && self.queries.contains_key(&id)
    }

    pub fn focused_group(&self) -> Option<u64> {
        self.focused.filter(|id| self.queries.contains_key(id))
    }

    pub fn query(&self, id: u64) -> Option<&str> {
        self.queries.get(&id).map(String::as_str)
    }

    /// Non-empty trimmed query actively filtering group `id`.
    pub fn active_query(&self, id: u64) -> Option<&str> {
        self.queries.get(&id).map(|q| q.trim()).filter(|q| !q.is_empty())
    }

    pub fn is_filtered(&self, id: u64) -> bool {
        self.active_query(id).is_some()
    }

    pub fn open(&mut self, id: u64) {
        self.queries.entry(id).or_default();
        self.focused = Some(id);
        self.high_surrogate = None;
    }

    pub fn unfocus(&mut self, id: u64) {
        if self.focused == Some(id) {
            self.focused = None;
            self.high_surrogate = None;
        }
    }

    pub fn close(&mut self, id: u64) -> bool {
        if self.focused == Some(id) {
            self.focused = None;
            self.high_surrogate = None;
        }
        self.queries.remove(&id).is_some()
    }

    pub fn clear_all(&mut self) {
        self.queries.clear();
        self.focused = None;
        self.high_surrogate = None;
    }

    /// Append one UTF-16 code unit from `WM_CHAR` to `id`'s query. Returns true when text changed.
    pub fn push_utf16(&mut self, id: u64, unit: u16) -> bool {
        let high = self.high_surrogate.take();
        if (0xD800..=0xDBFF).contains(&unit) {
            self.high_surrogate = Some(unit);
            return false;
        }
        let ch = if (0xDC00..=0xDFFF).contains(&unit) {
            let Some(high) = high else { return false };
            match char::decode_utf16([high, unit]).next() {
                Some(Ok(c)) => c,
                _ => return false,
            }
        } else {
            let Some(c) = char::from_u32(u32::from(unit)) else { return false };
            c
        };
        if ch.is_control() {
            return false;
        }
        let Some(query) = self.queries.get_mut(&id) else { return false };
        if query.chars().count() >= MAX_QUERY_CHARS {
            return false;
        }
        query.push(ch);
        true
    }

    pub fn push_str(&mut self, id: u64, text: &str) -> bool {
        let Some(query) = self.queries.get_mut(&id) else { return false };
        let mut changed = false;
        for ch in text.chars() {
            if ch.is_control() {
                continue;
            }
            if query.chars().count() >= MAX_QUERY_CHARS {
                break;
            }
            query.push(ch);
            changed = true;
        }
        changed
    }

    pub fn backspace(&mut self, id: u64, all: bool) -> bool {
        self.high_surrogate = None;
        let Some(query) = self.queries.get_mut(&id) else { return false };
        if query.is_empty() {
            return false;
        }
        if all {
            query.clear();
            true
        } else {
            query.pop().is_some()
        }
    }
}

/// Geometry of the pinned bar inside a Corral/Gate body (group-window physical pixels).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BarLayout {
    pub outer: Rect,
    pub pill: Rect,
    pub icon: Rect,
    pub text: Rect,
    pub close: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BarHit {
    Input,
    Close,
}

pub(super) fn bar_layout(body: Rect, dpi: u32) -> BarLayout {
    let h = to_px(BAR_HEIGHT_DIP, dpi).min(body.height().max(0));
    let outer = Rect::new(body.left, body.top, body.right, body.top + h);
    let pad_x = to_px(6, dpi);
    let pad_y = to_px(3, dpi);
    let pill = Rect::new(
        (outer.left + pad_x).min(outer.right),
        (outer.top + pad_y).min(outer.bottom),
        (outer.right - pad_x).max(outer.left),
        (outer.bottom - pad_y).max(outer.top),
    );
    let slot = to_px(20, dpi).min(pill.width() / 3).max(0);
    let icon = Rect::new(pill.left + to_px(2, dpi), pill.top, (pill.left + to_px(2, dpi) + slot).min(pill.right), pill.bottom);
    let close = Rect::new((pill.right - slot - to_px(2, dpi)).max(icon.right), pill.top, pill.right - to_px(2, dpi), pill.bottom);
    let text = Rect::new(icon.right + to_px(2, dpi), pill.top, (close.left - to_px(4, dpi)).max(icon.right), pill.bottom);
    BarLayout { outer, pill, icon, text, close }
}

pub(super) fn hit_bar(layout: &BarLayout, point: (i32, i32)) -> Option<BarHit> {
    if !layout.outer.contains(point.0, point.1) {
        return None;
    }
    if layout.close.contains(point.0, point.1) {
        Some(BarHit::Close)
    } else {
        Some(BarHit::Input)
    }
}

/// Read single-line Unicode text from the Windows clipboard (best effort; `None` if unavailable).
pub(super) fn read_clipboard_text() -> Option<String> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        if OpenClipboard(None).is_err() {
            return None;
        }
        let result = GetClipboardData(CF_UNICODETEXT).ok().and_then(|handle| {
            let hglobal = windows::Win32::Foundation::HGLOBAL(handle.0);
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while len < 512 && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(hglobal);
            Some(text)
        });
        let _ = CloseClipboard();
        result
    }
}

/// Draw the pinned inline search bar (or Smart Gate filter badge bar) inside `body`.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_bar(
    ctx: &Ctx,
    body: Rect,
    dpi: u32,
    search_open: bool,
    focused: bool,
    query: &str,
    filter_summary: Option<&str>,
    shown_count: usize,
    total_count: usize,
    is_gate: bool,
) -> windows::core::Result<()> {
    let lay = bar_layout(body, dpi);
    if lay.pill.width() <= 8 || lay.pill.height() <= 8 {
        return Ok(());
    }
    let scale = dpi as f32 / 96.0;
    let radius = 5.0 * scale;
    let pill_r = RectF::new(lay.pill.left as f32, lay.pill.top as f32, lay.pill.right as f32, lay.pill.bottom as f32);
    let bg = if focused { Rgba::new(20, 22, 27, 236) } else { Rgba::new(22, 24, 29, 206) };
    let border = if focused {
        Rgba::new(224, 150, 56, 235) // Corral amber focus border
    } else if !search_open && filter_summary.is_some() {
        Rgba::new(224, 150, 56, 150)
    } else {
        Rgba::new(255, 255, 255, 48)
    };
    ctx.fill_rounded_rect(pill_r, radius, bg)?;
    ctx.stroke_rounded_rect(pill_r, radius, if focused { 1.4 * scale } else { 1.0 }, border)?;

    // Left glyph: magnifying glass for search, funnel for filter-only bar.
    let icon_color = if focused || (!search_open && filter_summary.is_some()) {
        Rgba::new(224, 150, 56, 255)
    } else {
        Rgba::new(190, 196, 206, 220)
    };
    let icon_r = RectF::new(lay.icon.left as f32, lay.icon.top as f32, lay.icon.right as f32, lay.icon.bottom as f32);
    let icon_glyph = if search_open { "\u{E721}" } else { "\u{E71C}" };
    let glyph_style = TextStyle {
        family: crate::glyphs::FLUENT,
        size_px: 11.0 * scale,
        weight: 400,
        color: icon_color,
        align: Align::Center,
        shadow: None,
    };
    ctx.draw_text(icon_glyph, icon_r, &glyph_style)?;

    // Right close/clear button (`×`).
    let close_r = RectF::new(lay.close.left as f32, lay.close.top as f32, lay.close.right as f32, lay.close.bottom as f32);
    let close_style = TextStyle {
        family: crate::glyphs::FLUENT,
        size_px: 9.5 * scale,
        weight: 400,
        color: Rgba::new(195, 200, 210, 210),
        align: Align::Center,
        shadow: None,
    };
    ctx.draw_text("\u{E8BB}", close_r, &close_style)?;

    // Optional match counter right next to the close button.
    let font_px = 12.0 * scale;
    let count_text = if search_open && !query.trim().is_empty() {
        Some(format!("{shown_count} / {total_count}"))
    } else if !search_open && filter_summary.is_some() {
        Some(format!("{shown_count} / {total_count}"))
    } else {
        None
    };
    let mut text_right = lay.text.right as f32;
    if let Some(count) = &count_text {
        let count_w = measure_text(count, style::FONT, 11.0 * scale, 400)
            .map(|(w, _)| w + 8.0 * scale)
            .unwrap_or(44.0 * scale);
        let count_left = (text_right - count_w).max(lay.text.left as f32 + 40.0 * scale);
        if count_left < text_right {
            let count_color = if shown_count == 0 {
                Rgba::new(235, 130, 105, 240)
            } else {
                Rgba::new(172, 178, 190, 225)
            };
            let count_style = TextStyle {
                family: style::FONT,
                size_px: 11.0 * scale,
                weight: 400,
                color: count_color,
                align: Align::Right,
                shadow: None,
            };
            ctx.draw_text(count, RectF::new(count_left, lay.text.top as f32, text_right, lay.text.bottom as f32), &count_style)?;
            text_right = (count_left - 4.0 * scale).max(lay.text.left as f32);
        }
    }

    // Query or placeholder or Smart Gate filter summary.
    let text_rect = RectF::new(lay.text.left as f32, lay.text.top as f32, text_right, lay.text.bottom as f32);
    if text_rect.right > text_rect.left + 4.0 {
        let (display, color) = if search_open {
            if query.is_empty() {
                let placeholder = match filter_summary {
                    Some(f) => format!("Search ({f})…"),
                    None if is_gate => "Search in this Gate…".to_string(),
                    None => "Search in this Corral…".to_string(),
                };
                (placeholder, Rgba::new(155, 162, 174, 210))
            } else {
                (query.to_string(), Rgba::new(244, 246, 250, 255))
            }
        } else {
            let summary = filter_summary.unwrap_or("");
            (format!("Filter: {summary}"), Rgba::new(238, 224, 198, 240))
        };
        let text_style = TextStyle {
            family: style::FONT,
            size_px: font_px,
            weight: 400,
            color,
            align: Align::Left,
            shadow: None,
        };
        ctx.with_clip(text_rect, |ctx| {
            ctx.draw_text(&display, text_rect, &text_style)?;
            if search_open && focused {
                let caret_offset = if query.is_empty() {
                    0.0
                } else {
                    measure_text(query, style::FONT, font_px, 400).map(|(w, _)| w + 1.0).unwrap_or(0.0)
                };
                let cx = (text_rect.left + caret_offset).min(text_rect.right - 1.5 * scale);
                let cy_top = text_rect.top + 4.0 * scale;
                let cy_bot = text_rect.bottom - 4.0 * scale;
                if cy_bot > cy_top {
                    ctx.fill_rect(
                        RectF::new(cx, cy_top, cx + (1.5 * scale).max(1.0), cy_bot),
                        Rgba::new(224, 150, 56, 255),
                    )?;
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

impl App {
    /// True when group `id` displays the pinned top bar (inline search or Smart Gate filter).
    pub(super) fn group_has_top_bar(&self, id: u64) -> bool {
        self.group_search.is_open(id)
            || self.layout.groups.iter().any(|g| {
                g.id == id
                    && matches!(g.content, GroupContent::Portal { .. })
                    && g.gate_filter.as_ref().is_some_and(crate::gate_filter::GateFilter::is_active)
            })
    }

    pub(super) fn group_top_bar_height(&self, id: u64, dpi: u32) -> i32 {
        if self.group_has_top_bar(id) {
            to_px(BAR_HEIGHT_DIP, dpi)
        } else {
            0
        }
    }

    /// Number of items in `group` before inline search (still respecting any Smart Gate filter).
    pub(super) fn group_unsearched_count(&self, group: &crate::model::Group) -> usize {
        match &group.content {
            GroupContent::Items { items } => items
                .iter()
                .filter(|name| self.items.iter().any(|i| i.gate.is_none() && i.shell.parsing_name.eq_ignore_ascii_case(name)))
                .count(),
            GroupContent::Portal { .. } => {
                let now = group.gate_filter.as_ref().and_then(|f| f.recent_days).filter(|d| *d > 0)
                    .map(|_| crate::gate_filter::now_unix_secs()).unwrap_or(0);
                self.items
                    .iter()
                    .filter(|i| i.gate == Some(group.id))
                    .filter(|i| group.gate_filter.as_ref().is_none_or(|f| f.matches(&i.shell, now)))
                    .count()
            }
            GroupContent::Notes { .. } => 0,
        }
    }

    /// Open and focus the inline search bar inside Corral or Gate `id`.
    pub(super) fn open_group_search(&mut self, id: u64) {
        if self.layout.groups.iter().any(|g| g.id == id && !crate::tabs::body_visible(&self.layout.groups, g)) {
            self.select_tab(id);
        }
        // Unfold if currently rolled up so the user can see the search bar immediately.
        if self.layout.groups.iter().any(|g| g.id == id && g.roll != RollState::Expanded) {
            self.toggle_roll(id);
        }
        self.type_ahead.clear();
        self.group_search.open(id);
        if let Some(g) = self.layout.group_mut(id) {
            g.scroll = 0;
        }
        if let Some(bar) = self.scrollbars.get(&id) {
            bar.seed(0, self.group_dpi(id));
        }
        if let Some(hwnd) = self.groups.iter().find(|g| g.id == id).map(|g| g.hwnd) {
            self.peek_set_focus(hwnd);
        }
        self.rerender_group(id);
    }

    pub(super) fn close_group_search(&mut self, id: u64) {
        if !self.group_search.close(id) {
            return;
        }
        if let Some(g) = self.layout.group_mut(id) {
            g.scroll = 0;
        }
        if let Some(bar) = self.scrollbars.get(&id) {
            bar.seed(0, self.group_dpi(id));
        }
        self.drop_item_hover(id);
        self.rerender_group(id);
    }

    /// Handle mouse messages over the pinned search/filter bar before header or body input sees them.
    pub(super) fn group_search_mouse(&mut self, index: usize, msg: u32, point: (i32, i32)) -> bool {
        let id = self.groups[index].id;
        if !self.group_has_top_bar(id) {
            return false;
        }
        let body = self.groups[index].body;
        let dpi = self.group_dpi(id);
        let lay = bar_layout(body, dpi);
        let hit = hit_bar(&lay, point);

        if msg == WM_SETCURSOR {
            let mut cursor = windows::Win32::Foundation::POINT::default();
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor);
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(self.groups[index].hwnd, &mut cursor);
            }
            if let Some(hit) = hit_bar(&lay, (cursor.x, cursor.y)) {
                let shape = match hit {
                    BarHit::Close => IDC_HAND,
                    BarHit::Input if self.group_search.is_open(id) => IDC_IBEAM,
                    BarHit::Input => IDC_HAND,
                };
                unsafe { SetCursor(LoadCursorW(None, shape).unwrap_or_default()); }
                return true;
            }
            return false;
        }

        let Some(hit) = hit else {
            // Clicking outside the bar in the same group unfocuses the caret while keeping results filtered.
            if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN) && self.group_search.is_focused(id) {
                self.group_search.unfocus(id);
                self.render_group(index);
            }
            return false;
        };

        if !matches!(self.drag, Drag::None) {
            return matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK);
        }

        match msg {
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                match hit {
                    BarHit::Close => {
                        if self.group_search.is_open(id) {
                            self.close_group_search(id);
                        } else {
                            self.set_gate_filter(id, None);
                        }
                    }
                    BarHit::Input => {
                        self.open_group_search(id);
                    }
                }
                true
            }
            WM_MOUSEMOVE | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_RBUTTONDBLCLK => true,
            _ => false,
        }
    }

    /// Route `WM_CHAR` into the active inline search bar when focused. Returns `true` if consumed.
    pub(super) fn group_search_char(&mut self, id: u64, unit: u16) -> bool {
        if !self.group_search.is_focused(id) {
            return false;
        }
        let (ctrl, lalt, ralt) = unsafe {
            (
                GetKeyState(VK_CONTROL.0 as i32) < 0,
                GetKeyState(VK_LMENU.0 as i32) < 0,
                GetKeyState(VK_RMENU.0 as i32) < 0,
            )
        };
        if !super::type_ahead::is_text_char(unit, ctrl, lalt, ralt) {
            return true;
        }
        if self.group_search.push_utf16(id, unit) {
            self.on_group_search_query_changed(id);
        }
        true
    }

    /// Route `WM_KEYDOWN` while a group's inline search bar is focused.
    pub(super) fn group_search_keydown(&mut self, id: u64, vk: u16) -> Option<LRESULT> {
        if !self.group_search.is_focused(id) {
            return None;
        }
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 && GetKeyState(VK_RMENU.0 as i32) >= 0 };
        match vk {
            k if k == VK_ESCAPE.0 => {
                self.close_group_search(id);
                Some(LRESULT(0))
            }
            k if k == VK_BACK.0 => {
                if self.group_search.backspace(id, ctrl) {
                    self.on_group_search_query_changed(id);
                }
                Some(LRESULT(0))
            }
            k if ctrl && k == b'V' as u16 => {
                if let Some(text) = read_clipboard_text() {
                    if self.group_search.push_str(id, &text) {
                        self.on_group_search_query_changed(id);
                    }
                }
                Some(LRESULT(0))
            }
            k if ctrl && k == b'F' as u16 => Some(LRESULT(0)),
            k if k == VK_DOWN.0 || k == VK_UP.0 => {
                self.step_group_search_selection(id, k == VK_DOWN.0);
                Some(LRESULT(0))
            }
            k if k == VK_RETURN.0 => {
                self.open_group_search_selection(id);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn on_group_search_query_changed(&mut self, id: u64) {
        if let Some(g) = self.layout.group_mut(id) {
            g.scroll = 0;
        }
        if let Some(bar) = self.scrollbars.get(&id) {
            bar.seed(0, self.group_dpi(id));
        }
        self.drop_item_hover(id);
        // Auto-select the first matching item so pressing Enter opens it immediately.
        let order = self.container_order(Some(id));
        let gate = self.portals.contains_key(&id).then_some(id);
        let before = self.selected_keys();
        for item in &mut self.items {
            item.selected = false;
        }
        if let Some(first) = order.first() {
            if let Some(item) = self.items.iter_mut().find(|i| i.gate == gate && i.shell.parsing_name.eq_ignore_ascii_case(first)) {
                item.selected = true;
            }
            let key = ItemKey::new(gate, first.clone());
            self.selection.anchor = Some(key.clone());
            self.selection.focus = Some(key);
        }
        self.repaint_selection(&before, false, Some(id));
    }

    fn step_group_search_selection(&mut self, id: u64, forward: bool) {
        let order = self.container_order(Some(id));
        if order.is_empty() {
            return;
        }
        let gate = self.portals.contains_key(&id).then_some(id);
        let current = self
            .selection
            .focus
            .as_ref()
            .filter(|f| f.gate == gate)
            .and_then(|f| order.iter().position(|n| n.eq_ignore_ascii_case(&f.name)));
        let next = match (current, forward) {
            (None, true) => 0,
            (None, false) => order.len() - 1,
            (Some(i), true) => (i + 1) % order.len(),
            (Some(i), false) => if i == 0 { order.len() - 1 } else { i - 1 },
        };
        let target = &order[next];
        let before = self.selected_keys();
        for item in &mut self.items {
            item.selected = item.gate == gate && item.shell.parsing_name.eq_ignore_ascii_case(target);
        }
        let key = ItemKey::new(gate, target.clone());
        self.selection.anchor = Some(key.clone());
        self.selection.focus = Some(key);
        self.scroll_item_into_view(id, next);
        self.repaint_selection(&before, false, Some(id));
    }

    fn open_group_search_selection(&mut self, id: u64) {
        let order = self.container_order(Some(id));
        if order.is_empty() {
            return;
        }
        let gate = self.portals.contains_key(&id).then_some(id);
        let target = self
            .selection
            .focus
            .as_ref()
            .filter(|f| f.gate == gate)
            .and_then(|f| order.iter().find(|n| n.eq_ignore_ascii_case(&f.name)))
            .or_else(|| order.first())
            .cloned();
        let Some(name) = target else { return };
        if self.gate_open(&name, Some(id)) {
            self.close_group_search(id);
            return;
        }
        let _ = shell::open_item(&name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_handles_utf16_polish_surrogates_backspace_and_close() {
        let mut st = State::default();
        assert!(!st.is_open(1));
        st.open(1);
        assert!(st.is_open(1) && st.is_focused(1));
        assert_eq!(st.active_query(1), None);

        assert!(st.push_utf16(1, 'ł' as u16));
        assert!(st.push_utf16(1, 'ó' as u16));
        assert_eq!(st.active_query(1), Some("łó"));

        // Surrogate pair (U+1F4C1 📁 = D83D DCC1).
        assert!(!st.push_utf16(1, 0xD83D));
        assert!(st.push_utf16(1, 0xDCC1));
        assert_eq!(st.query(1), Some("łó📁"));

        assert!(st.backspace(1, false));
        assert_eq!(st.query(1), Some("łó"));
        assert!(st.backspace(1, true));
        assert_eq!(st.query(1), Some(""));
        assert!(!st.is_filtered(1));

        assert!(st.close(1));
        assert!(!st.is_open(1) && !st.is_focused(1));
    }

    #[test]
    fn bar_layout_and_hit_testing_scale_cleanly_across_dpis() {
        for dpi in [96, 120, 144, 192, 240] {
            let body = Rect::new(0, 0, to_px(320, dpi), to_px(240, dpi));
            let lay = bar_layout(body, dpi);
            assert_eq!(lay.outer.height(), to_px(BAR_HEIGHT_DIP, dpi));
            assert!(lay.pill.width() > 0 && lay.pill.height() > 0);
            assert!(lay.icon.right <= lay.text.left);
            assert!(lay.text.right <= lay.close.left);
            assert_eq!(
                hit_bar(&lay, ((lay.close.left + lay.close.right) / 2, (lay.close.top + lay.close.bottom) / 2)),
                Some(BarHit::Close)
            );
            assert_eq!(
                hit_bar(&lay, ((lay.text.left + lay.text.right) / 2, (lay.text.top + lay.text.bottom) / 2)),
                Some(BarHit::Input)
            );
            assert_eq!(hit_bar(&lay, (lay.outer.left + 10, lay.outer.bottom + 5)), None);
        }
    }
}
