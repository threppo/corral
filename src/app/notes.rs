//! Sticky Note / Checklist Corral (`GroupContent::Notes`): pure-Direct2D note & checklist rendering,
//! one-click checkbox toggling, and an in-place multiline Win32 editor (`Double-click` or menu).
//!
//! Works seamlessly with Tabs, Fold/Roll-up, Blur, Camouflage, Ranges, Undo/Redo, and Glance.

use super::{APP, App, EM_SETSEL, log};
use crate::geometry::{Rect, to_px};
use crate::model::{GroupContent, RollState};
use crate::render::{Align, Ctx, RectF, Rgba, TextStyle, measure_text};
use crate::style;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, HBRUSH, HFONT, HGDIOBJ, SetBkColor, SetTextColor,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const PAD_X_DIP: i32 = 12;
const PAD_Y_DIP: i32 = 10;
const LINE_H_DIP: i32 = 22;
const CHECK_SZ_DIP: i32 = 14;
const MAX_NOTE_CHARS: usize = 16_384;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const SUBCLASS_ID: usize = 0x4E4F_5445;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineKind {
    Plain,
    Heading,
    Todo { checked: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NoteLine {
    pub raw_index: usize,
    pub kind: LineKind,
    pub text: String,
}

/// Active in-place multiline editor for one Note Corral (`None` when not editing).
pub(super) struct NoteEditor {
    pub group_id: u64,
    pub hwnd: HWND,
    font: HFONT,
    bg_brush: HBRUSH,
    bg_color: COLORREF,
    fg_color: COLORREF,
}

impl Drop for NoteEditor {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.0.is_null() {
                let _ = DestroyWindow(self.hwnd);
            }
            if !self.font.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.font.0));
            }
            if !self.bg_brush.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.bg_brush.0));
            }
        }
    }
}

/// Parse markdown-style lines: `- [ ] `, `- [x] `, `* [ ] `, `[ ] `, `[x] `, `# Heading`, or plain text.
pub(crate) fn parse_lines(text: &str) -> Vec<NoteLine> {
    if text.is_empty() {
        return Vec::new();
    }
    text.split('\n')
        .enumerate()
        .map(|(raw_index, raw)| {
            let line = raw.trim_end_matches('\r');
            let trimmed = line.trim_start();
            if let Some((checked, rest)) = parse_todo_prefix(trimmed) {
                NoteLine {
                    raw_index,
                    kind: LineKind::Todo { checked },
                    text: rest.to_string(),
                }
            } else if let Some(heading) = trimmed.strip_prefix("# ") {
                NoteLine {
                    raw_index,
                    kind: LineKind::Heading,
                    text: heading.to_string(),
                }
            } else {
                NoteLine {
                    raw_index,
                    kind: LineKind::Plain,
                    text: line.to_string(),
                }
            }
        })
        .collect()
}

fn parse_todo_prefix(trimmed: &str) -> Option<(bool, &str)> {
    let body = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .unwrap_or(trimmed);
    if let Some(rest) = body.strip_prefix("[ ]") {
        let rest = rest.strip_prefix(' ').unwrap_or(rest);
        Some((false, rest))
    } else if let Some(rest) = body
        .strip_prefix("[x]")
        .or_else(|| body.strip_prefix("[X]"))
    {
        let rest = rest.strip_prefix(' ').unwrap_or(rest);
        Some((true, rest))
    } else {
        None
    }
}

/// Toggle checkbox state on line `line_index`; returns `Some(new_text)` when that line is a todo.
pub(crate) fn toggle_checkbox(text: &str, line_index: usize) -> Option<String> {
    let mut lines: Vec<String> = text.split('\n').map(|s| s.trim_end_matches('\r').to_string()).collect();
    let line = lines.get_mut(line_index)?;
    let indent_len = line.len() - line.trim_start().len();
    let indent = &line[..indent_len];
    let trimmed = &line[indent_len..];
    let (bullet, rest) = if let Some(r) = trimmed.strip_prefix("- ") {
        ("- ", r)
    } else if let Some(r) = trimmed.strip_prefix("* ") {
        ("* ", r)
    } else {
        ("", trimmed)
    };
    let flipped = if let Some(after) = rest.strip_prefix("[ ]") {
        format!("{indent}{bullet}[x]{after}")
    } else if let Some(after) = rest.strip_prefix("[x]").or_else(|| rest.strip_prefix("[X]")) {
        format!("{indent}{bullet}[ ]{after}")
    } else {
        return None;
    };
    *line = flipped;
    Some(lines.join("\n"))
}

/// Append a blank checklist item (`- [ ] `) cleanly onto the end of `text`.
pub(crate) fn append_todo_template(text: &str) -> String {
    if text.is_empty() {
        "- [ ] ".to_string()
    } else if text.ends_with('\n') {
        format!("{text}- [ ] ")
    } else {
        format!("{text}\n- [ ] ")
    }
}

/// Total rendered content height of `text` inside a Note Corral body, in physical pixels.
pub(crate) fn content_height_px(text: &str, dpi: u32) -> i32 {
    let lines = parse_lines(text).len().max(1) as i32;
    to_px(PAD_Y_DIP * 2 + lines * LINE_H_DIP, dpi)
}

/// Hit-test a body-local point against rendered checkboxes; returns `Some(raw_index)` if hit.
pub(crate) fn hit_checkbox(
    body: Rect,
    dpi: u32,
    scroll_px: i32,
    text: &str,
    point: (i32, i32),
) -> Option<usize> {
    if !body.contains(point.0, point.1) {
        return None;
    }
    let pad_x = to_px(PAD_X_DIP, dpi);
    let pad_y = to_px(PAD_Y_DIP, dpi);
    let line_h = to_px(LINE_H_DIP, dpi).max(1);
    let hit_w = to_px(CHECK_SZ_DIP + 10, dpi);
    let lines = parse_lines(text);
    for (i, line) in lines.iter().enumerate() {
        if !matches!(line.kind, LineKind::Todo { .. }) {
            continue;
        }
        let y0 = body.top + pad_y + i as i32 * line_h - scroll_px;
        let y1 = y0 + line_h;
        let r = Rect::new(body.left + pad_x - to_px(4, dpi), y0, body.left + pad_x + hit_w, y1);
        if r.contains(point.0, point.1) {
            return Some(line.raw_index);
        }
    }
    None
}

/// Draw the body of a Sticky Note / Checklist Corral with pure Direct2D.
pub(super) fn draw_notes_body(
    ctx: &Ctx,
    body: Rect,
    dpi: u32,
    scroll_px: i32,
    text: &str,
    text_color: Rgba,
) -> windows::core::Result<()> {
    let pad_x = to_px(PAD_X_DIP, dpi) as f32;
    let pad_y = to_px(PAD_Y_DIP, dpi) as f32;
    let line_h = to_px(LINE_H_DIP, dpi) as f32;
    let check_sz = to_px(CHECK_SZ_DIP, dpi) as f32;
    let scale = dpi as f32 / 96.0;
    let clip = RectF::new(body.left as f32, body.top as f32, body.right as f32, body.bottom as f32);

    ctx.with_clip(clip, |ctx| {
        let lines = parse_lines(text);
        if lines.is_empty() || text.trim().is_empty() {
            let hint_style = TextStyle {
                family: style::FONT,
                size_px: 12.5 * scale,
                weight: 400,
                color: Rgba { a: 145, ..text_color },
                align: Align::Left,
                shadow: None,
            };
            ctx.draw_text(
                "Double-click to write notes or - [ ] checklist items…",
                RectF::new(
                    body.left as f32 + pad_x,
                    body.top as f32 + pad_y,
                    (body.right as f32 - pad_x).max(body.left as f32 + pad_x + 1.0),
                    body.top as f32 + pad_y + line_h * 2.0,
                ),
                &hint_style,
            )?;
            return Ok(());
        }

        let base_font = 13.0 * scale;
        let heading_font = 14.0 * scale;
        let shadow = if text_color.r > 180 {
            Some((Rgba::new(0, 0, 0, 110), 1.0, 1.0))
        } else {
            None
        };

        for (i, line) in lines.iter().enumerate() {
            let y0 = body.top as f32 + pad_y + i as f32 * line_h - scroll_px as f32;
            let y1 = y0 + line_h;
            if y1 < body.top as f32 || y0 > body.bottom as f32 {
                continue;
            }
            match line.kind {
                LineKind::Todo { checked } => {
                    let box_left = body.left as f32 + pad_x;
                    let box_top = y0 + (line_h - check_sz) * 0.5;
                    let box_r = RectF::new(box_left, box_top, box_left + check_sz, box_top + check_sz);
                    let rad = 3.5 * scale;
                    if checked {
                        ctx.fill_rounded_rect(box_r, rad, Rgba::new(224, 150, 56, 235))?;
                        let check_style = TextStyle {
                            family: crate::glyphs::FLUENT,
                            size_px: 10.0 * scale,
                            weight: 600,
                            color: Rgba::new(20, 22, 26, 255),
                            align: Align::Center,
                            shadow: None,
                        };
                        ctx.draw_text("\u{E73E}", box_r, &check_style)?;
                    } else {
                        ctx.fill_rounded_rect(box_r, rad, Rgba::new(0, 0, 0, 48))?;
                        ctx.stroke_rounded_rect(box_r, rad, (1.2 * scale).max(1.0), Rgba { a: 185, ..text_color })?;
                    }
                    let tx = box_r.right + 8.0 * scale;
                    let tr = RectF::new(tx, y0, (body.right as f32 - pad_x).max(tx + 1.0), y1);
                    let st = TextStyle {
                        family: style::FONT,
                        size_px: base_font,
                        weight: 400,
                        color: if checked { Rgba { a: 145, ..text_color } } else { text_color },
                        align: Align::Left,
                        shadow: if checked { None } else { shadow },
                    };
                    ctx.draw_text(&line.text, tr, &st)?;
                    if checked && !line.text.is_empty() {
                        let w = measure_text(&line.text, style::FONT, base_font, 400)
                            .map(|(w, _)| w)
                            .unwrap_or(0.0)
                            .min(tr.right - tr.left);
                        let mid_y = y0 + line_h * 0.52;
                        ctx.stroke_line((tx, mid_y), (tx + w, mid_y), 1.0, Rgba { a: 120, ..text_color })?;
                    }
                }
                LineKind::Heading => {
                    let tr = RectF::new(
                        body.left as f32 + pad_x,
                        y0,
                        (body.right as f32 - pad_x).max(body.left as f32 + pad_x + 1.0),
                        y1,
                    );
                    let st = TextStyle {
                        family: style::FONT,
                        size_px: heading_font,
                        weight: 600,
                        color: text_color,
                        align: Align::Left,
                        shadow,
                    };
                    ctx.draw_text(&line.text, tr, &st)?;
                }
                LineKind::Plain => {
                    let tr = RectF::new(
                        body.left as f32 + pad_x,
                        y0,
                        (body.right as f32 - pad_x).max(body.left as f32 + pad_x + 1.0),
                        y1,
                    );
                    let st = TextStyle {
                        family: style::FONT,
                        size_px: base_font,
                        weight: 400,
                        color: text_color,
                        align: Align::Left,
                        shadow,
                    };
                    ctx.draw_text(&line.text, tr, &st)?;
                }
            }
        }
        Ok(())
    })
}

unsafe extern "system" fn note_edit_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let finish = match msg {
        WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => Some(false),
        WM_KEYDOWN
            if wparam.0 == VK_RETURN.0 as usize
                && unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 =>
        {
            Some(true)
        }
        WM_KILLFOCUS => Some(true),
        _ => None,
    };
    // Eat the queued Ctrl+Enter (LF 0x0A / CR 0x0D with Ctrl) and Esc (0x1B) chars so they
    // never insert a stray newline or beep inside the multiline EDIT before commit arrives.
    if msg == WM_CHAR {
        let ch = wparam.0 as u32;
        let ctrl_down = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        if ch == 0x1B || ch == 0x0A || (ch == 0x0D && ctrl_down) {
            return LRESULT(0);
        }
    }
    if let Some(commit) = finish {
        unsafe {
            let _ = PostMessageW(hwnd, WM_APP + 2, WPARAM(commit as usize), LPARAM(0));
        }
        if msg == WM_KEYDOWN {
            return LRESULT(0);
        }
    }
    if msg == WM_APP + 2 {
        APP.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                if let Some(app) = guard.as_mut() {
                    app.finish_note_edit(wparam.0 != 0);
                }
            }
        });
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

pub(crate) fn copy_text_to_clipboard(text: &str) {
    use windows::Win32::Foundation::GlobalFree;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
    };
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        if OpenClipboard(HWND::default()).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
            let ptr = GlobalLock(hmem) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                let _ = GlobalUnlock(hmem);
                if SetClipboardData(
                    13, /* CF_UNICODETEXT */
                    windows::Win32::Foundation::HANDLE(hmem.0),
                )
                .is_err()
                {
                    let _ = GlobalFree(hmem);
                }
            } else {
                let _ = GlobalFree(hmem);
            }
        }
        let _ = CloseClipboard();
    }
}

impl App {
    pub(super) fn note_editor_open(&self) -> bool {
        self.note_editor.is_some()
    }

    pub(super) fn note_editor_ctlcolor(&self, hdc: windows::Win32::Graphics::Gdi::HDC, ctrl: HWND) -> Option<LRESULT> {
        let ed = self.note_editor.as_ref()?;
        if ed.hwnd != ctrl {
            return None;
        }
        unsafe {
            SetTextColor(hdc, ed.fg_color);
            SetBkColor(hdc, ed.bg_color);
        }
        Some(LRESULT(ed.bg_brush.0 as isize))
    }

    pub(super) fn start_note_edit(&mut self, group_id: u64) {
        if self.layout.desktop_locked {
            return;
        }
        self.finish_note_edit(true);
        self.finish_rename(true);
        let Some(group) = self.layout.groups.iter().find(|g| g.id == group_id).cloned() else {
            return;
        };
        let GroupContent::Notes { text } = &group.content else {
            return;
        };
        let Some(gw) = self.groups.iter().find(|w| w.id == group_id) else {
            return;
        };
        let parent = gw.hwnd;
        let geo = self.group_geometry(&group);
        if geo.rolled {
            return;
        }
        let pad_x = to_px(8, geo.dpi);
        let pad_y = to_px(6, geo.dpi);
        // `geo.body` is already in parent-client pixels, matching `create_edit`'s coordinate space.
        let body = geo.body;
        let x0 = body.left + pad_x;
        let y0 = body.top + pad_y;
        let w = (body.width() - pad_x * 2).max(40);
        let h = (body.height() - pad_y * 2).max(32);
        let edit_rect = Rect::new(x0, y0, x0 + w, y0 + h);

        let crlf = text.replace("\r\n", "\n").replace('\n', "\r\n");
        let extra_style = WINDOW_STYLE(
            WS_VSCROLL.0
                | (ES_MULTILINE as u32)
                | (ES_AUTOVSCROLL as u32)
                | (ES_WANTRETURN as u32),
        );
        // Use `create_edit` (preview-host child or owned popup on desktop): children of an
        // `UpdateLayeredWindow` Corral are never painted by Windows.
        let Ok(hwnd) = self.create_edit(&crlf, extra_style, edit_rect, parent) else {
            log("notes: failed to create multiline EDIT");
            return;
        };

        let fx = self.group_effects(&group);
        let light_text = {
            let [r, g, b] = crate::camouflage::runtime::colorref_rgb(fx.label);
            (r as u32 + g as u32 + b as u32) / 3 > 127
        };
        let (bg_color, fg_color) = if light_text {
            (COLORREF(0x0024_1F1B), COLORREF(0x00FA_F6F2))
        } else {
            (COLORREF(0x00F6_F4F0), COLORREF(0x001E_1C1A))
        };
        let bg_brush = unsafe { CreateSolidBrush(bg_color) };
        let font = unsafe {
            CreateFontW(
                -to_px(13, geo.dpi),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                w!("Segoe UI"),
            )
        };
        unsafe {
            SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            SendMessageW(hwnd, EM_SETLIMITTEXT, WPARAM(MAX_NOTE_CHARS), LPARAM(0));
            let len = crlf.encode_utf16().count();
            SendMessageW(hwnd, EM_SETSEL, WPARAM(len), LPARAM(len as isize));
            let _ = SetWindowSubclass(hwnd, Some(note_edit_subclass), SUBCLASS_ID, 0);
            let (z, z_extra) = self.peek_edit_zorder();
            let _ = SetWindowPos(hwnd, z, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | z_extra);
            let _ = SetFocus(hwnd);
        }
        self.note_editor = Some(NoteEditor {
            group_id,
            hwnd,
            font,
            bg_brush,
            bg_color,
            fg_color,
        });
    }

    pub(super) fn finish_note_edit(&mut self, commit: bool) {
        let Some(editor) = self.note_editor.take() else {
            return;
        };
        let group_id = editor.group_id;
        // Verify the EDIT HWND is still alive before reading: a destroyed window returns 0
        // length and would otherwise overwrite the note with an empty string.
        let new_text = if commit
            && !editor.hwnd.0.is_null()
            && unsafe { IsWindow(editor.hwnd) }.as_bool()
        {
            unsafe {
                let len = GetWindowTextLengthW(editor.hwnd).max(0) as usize;
                let mut buf = vec![0u16; len + 1];
                let got = GetWindowTextW(editor.hwnd, &mut buf).max(0) as usize;
                Some(
                    String::from_utf16_lossy(&buf[..got])
                        .replace("\r\n", "\n")
                        .replace('\r', "\n"),
                )
            }
        } else {
            None
        };
        drop(editor);

        if let Some(text) = new_text {
            let changed = self
                .layout
                .groups
                .iter()
                .find(|g| g.id == group_id)
                .is_some_and(|g| matches!(&g.content, GroupContent::Notes { text: old } if *old != text));
            if changed {
                self.push_undo_before("edit note");
                if let Some(g) = self.layout.groups.iter_mut().find(|g| g.id == group_id) {
                    g.content = GroupContent::Notes { text };
                }
                self.save();
            }
        }
        self.rerender_group(group_id);
    }

    /// Locate the checklist line hit by a Corral-window-relative `point`.
    fn note_checkbox_line(&self, group_id: u64, point: (i32, i32)) -> Option<usize> {
        let group = self.layout.groups.iter().find(|g| g.id == group_id)?;
        let GroupContent::Notes { text } = &group.content else {
            return None;
        };
        let geo = self.group_geometry(group);
        if geo.rolled {
            return None;
        }
        let local_body = geo.body.offset(-geo.union.left, -geo.union.top);
        let scroll_px = to_px(group.scroll, geo.dpi);
        hit_checkbox(local_body, geo.dpi, scroll_px, text, point)
    }

    pub(super) fn note_hit_checkbox(&self, group_id: u64, point: (i32, i32)) -> bool {
        self.note_checkbox_line(group_id, point).is_some()
    }

    /// Handle a single left-click in a Note Corral's body: toggle a checkbox if clicked.
    pub(super) fn click_note_body(&mut self, group_id: u64, point: (i32, i32)) -> bool {
        if self.layout.desktop_locked {
            return false;
        }
        let Some(line_idx) = self.note_checkbox_line(group_id, point) else {
            return false;
        };
        let Some(text) = self.layout.groups.iter().find(|g| g.id == group_id).and_then(|g| {
            match &g.content {
                GroupContent::Notes { text } => Some(text.clone()),
                _ => None,
            }
        }) else {
            return false;
        };
        let Some(updated) = toggle_checkbox(&text, line_idx) else {
            return false;
        };
        self.push_undo_before("toggle checklist item");
        if let Some(g) = self.layout.groups.iter_mut().find(|g| g.id == group_id) {
            g.content = GroupContent::Notes { text: updated };
        }
        self.save();
        self.rerender_group(group_id);
        true
    }

    pub(super) fn add_note_checklist_item(&mut self, group_id: u64) {
        if self.layout.desktop_locked {
            return;
        }
        let Some(old) = self.layout.groups.iter().find(|g| g.id == group_id).and_then(|g| {
            match &g.content {
                GroupContent::Notes { text } => Some(text.clone()),
                _ => None,
            }
        }) else {
            return;
        };
        self.push_undo_before("add checklist item");
        if let Some(g) = self.layout.groups.iter_mut().find(|g| g.id == group_id) {
            g.content = GroupContent::Notes {
                text: append_todo_template(&old),
            };
        }
        self.save();
        self.rerender_group(group_id);
        self.start_note_edit(group_id);
    }

    pub(super) fn create_note_corral_quick(&mut self) {
        if self.settings.disabled || self.layout.desktop_locked {
            return;
        }
        let monitor = {
            let mut cursor = windows::Win32::Foundation::POINT::default();
            let under = unsafe { GetCursorPos(&mut cursor) }
                .ok()
                .and_then(|_| self.monitors.iter().find(|m| m.bounds.contains(cursor.x, cursor.y)));
            under.or_else(|| self.monitors.first()).cloned()
        };
        let Some(monitor) = monitor else {
            return;
        };
        let work_w = crate::geometry::to_dip(monitor.work.width(), monitor.dpi);
        let work_h = crate::geometry::to_dip(monitor.work.height(), monitor.dpi);
        let w = 280.min((work_w - 40).max(160));
        let h = 220.min((work_h - 40).max(120));
        let x = ((work_w - w) / 2).max(20);
        let y = ((work_h - h) / 3).max(20);
        let rect_dip = Rect::new(x, y, x + w, y + h);
        let id = self.add_created_group(
            "Notes".to_string(),
            monitor.name,
            rect_dip,
            GroupContent::Notes {
                text: "- [ ] First task\n- [ ] Second task".to_string(),
            },
            None,
        );
        if let Some(g) = self.layout.groups.iter_mut().find(|g| g.id == id) {
            g.roll = RollState::Expanded;
        }
        self.record_desk_edit();
        self.save();
        self.refresh_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_todos_headings_and_plain_lines() {
        let lines = parse_lines("# Today\n- [ ] Ship batch 2\n- [x] Done item\nplain note");
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].kind, LineKind::Heading);
        assert_eq!(lines[0].text, "Today");
        assert_eq!(lines[1].kind, LineKind::Todo { checked: false });
        assert_eq!(lines[1].text, "Ship batch 2");
        assert_eq!(lines[2].kind, LineKind::Todo { checked: true });
        assert_eq!(lines[2].text, "Done item");
        assert_eq!(lines[3].kind, LineKind::Plain);
    }

    #[test]
    fn toggles_checkbox_preserving_indent_and_bullet() {
        let src = "  - [ ] milk\n* [X] eggs\n[ ] bread\nplain";
        let t1 = toggle_checkbox(src, 0).unwrap();
        assert!(t1.starts_with("  - [x] milk\n"));
        let t2 = toggle_checkbox(&t1, 1).unwrap();
        assert!(t2.contains("\n* [ ] eggs\n"));
        let t3 = toggle_checkbox(&t2, 2).unwrap();
        assert!(t3.contains("\n[x] bread\n"));
        assert!(toggle_checkbox(src, 3).is_none());
    }

    #[test]
    fn checkbox_hit_testing_accounts_for_scroll() {
        let body = Rect::new(0, 30, 300, 200);
        let text = "Title\n- [ ] One\n- [x] Two";
        let y_row1 = body.top + to_px(PAD_Y_DIP + LINE_H_DIP + LINE_H_DIP / 2, 96);
        assert_eq!(hit_checkbox(body, 96, 0, text, (to_px(PAD_X_DIP + 6, 96), y_row1)), Some(1));
        assert_eq!(hit_checkbox(body, 96, 0, text, (200, y_row1)), None);
        assert_eq!(
            hit_checkbox(body, 96, to_px(LINE_H_DIP, 96), text, (to_px(PAD_X_DIP + 6, 96), y_row1)),
            Some(2)
        );
    }
}
