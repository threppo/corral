//! Sticky Note / Checklist Corral (`GroupContent::Notes`): pure-Direct2D note & checklist rendering,
//! one-click checkbox toggling, and an in-place multiline Win32 editor (`Double-click` or menu).
//!
//! Works seamlessly with Tabs, Fold/Roll-up, Blur, Camouflage, Ranges, Undo/Redo, and Glance.

use super::{APP, App, EM_SETSEL, log};
use crate::geometry::{Rect, to_px};
use crate::model::{GroupContent, RollState};
use crate::render::{Align, Ctx, RectF, Rgba, TextStyle, measure_text};
use crate::style;
use std::cell::Cell;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, GetDC, GetTextMetricsW, HBRUSH, HFONT, HGDIOBJ, ReleaseDC,
    SelectObject, SetBkColor, SetTextColor, TEXTMETRICW,
};
use windows::Win32::UI::Controls::{SetWindowTheme, ShowScrollBar};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_RETURN, VK_SHIFT,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const PAD_X_DIP: i32 = 12;
const PAD_Y_DIP: i32 = 10;
const LINE_H_DIP: i32 = 22;
const CHECK_SZ_DIP: i32 = 16;
const ADD_BTN_W_DIP: i32 = 96;
const ADD_BTN_H_DIP: i32 = 24;
const ADD_BTN_GAP_DIP: i32 = 6;
const MAX_NOTE_CHARS: usize = 16_384;
const EM_GETSEL: u32 = 0x00B0;
const EM_REPLACESEL: u32 = 0x00C2;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const EM_GETLINECOUNT: u32 = 0x00BA;
const EM_POSFROMCHAR: u32 = 0x00D6;
const EM_CHARFROMPOS: u32 = 0x00D7;
/// The checkboxes the editor shows; the note itself is stored with `- [ ] ` and `- [x] `.
const OPEN_BOX: char = '\u{2610}';
const DONE_BOX: char = '\u{2611}';
const SUBCLASS_ID: usize = 0x4E4F_5445;

thread_local! {
    /// Suppresses the queued `WM_CHAR('\r')` immediately after `SmartEnter` handles `VK_RETURN`.
    static EAT_NEXT_CR: Cell<bool> = const { Cell::new(false) };
}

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
    /// The text the editor opened with: closing it unchanged saves nothing, neither other spellings of a
    /// checkbox (`* [X]`) nor the blank one "+ Add task" put there.
    opened_with: String,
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

/// Split off the indent and a checkbox the editor shows: (indent, checked, text after the box and its space).
fn parse_box(line: &str) -> Option<(&str, bool, &str)> {
    let trimmed = line.trim_start();
    let checked = trimmed.starts_with(DONE_BOX);
    let rest = trimmed.strip_prefix([OPEN_BOX, DONE_BOX])?;
    Some((&line[..line.len() - trimmed.len()], checked, rest.strip_prefix(' ').unwrap_or(rest)))
}

/// The stored text as the editor shows it: real checkboxes, `\r\n` line ends.
fn to_editor(text: &str) -> String {
    let lines: Vec<String> = text.split('\n').map(|raw| {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim_start();
        match parse_todo_prefix(trimmed) {
            Some((checked, rest)) => format!("{}{} {rest}", &line[..line.len() - trimmed.len()], if checked { DONE_BOX } else { OPEN_BOX }),
            None => line.to_string(),
        }
    }).collect();
    lines.join("\r\n")
}

/// What the editor holds, in the stored form.
fn from_editor(text: &str) -> String {
    let lines: Vec<String> = text.replace("\r\n", "\n").replace('\r', "\n").split('\n').map(|line| match parse_box(line) {
        Some((indent, checked, rest)) => format!("{indent}- [{}] {rest}", if checked { 'x' } else { ' ' }),
        None => line.to_string(),
    }).collect();
    lines.join("\n")
}

/// UTF-16 range `(start, end)` of the line around `at`, without its line end.
fn line_range(utf16: &[u16], at: usize) -> (usize, usize) {
    let at = at.min(utf16.len());
    let start = utf16[..at].iter().rposition(|&c| c == b'\n' as u16).map_or(0, |i| i + 1);
    let end = utf16[at..].iter().position(|&c| c == b'\r' as u16 || c == b'\n' as u16).map_or(utf16.len(), |i| at + i);
    (start, end)
}

/// The checkbox on the line around `at`: (its position, the one it becomes with a click).
fn box_on_line(utf16: &[u16], at: usize) -> Option<(usize, char)> {
    let (start, end) = line_range(utf16, at);
    let line = String::from_utf16_lossy(&utf16[start..end]);
    let (indent, checked, _) = parse_box(&line)?;
    Some((start + indent.encode_utf16().count(), if checked { OPEN_BOX } else { DONE_BOX }))
}

/// The user just typed `- [ ] ` (or `[ ] `, `[] `, `- [x] `...) in front of the caret: the part to replace, and the
/// checkbox that takes its place.
fn typed_box(utf16: &[u16], caret: usize) -> Option<(usize, String)> {
    let caret = caret.min(utf16.len());
    let (start, _) = line_range(utf16, caret);
    let before = String::from_utf16_lossy(&utf16[start..caret]);
    let trimmed = before.trim_start();
    let typed = trimmed.strip_suffix(' ')?;
    let checked = match typed.strip_prefix("- ").or_else(|| typed.strip_prefix("* ")).unwrap_or(typed) {
        "[ ]" | "[]" => false,
        "[x]" | "[X]" => true,
        _ => return None,
    };
    Some((start + before.encode_utf16().count() - trimmed.encode_utf16().count(), format!("{} ", if checked { DONE_BOX } else { OPEN_BOX })))
}

/// Backspace right behind a checkbox removes the whole box: where it starts.
fn box_before(utf16: &[u16], caret: usize) -> Option<usize> {
    let (at, _) = box_on_line(utf16, caret)?;
    (caret == at + 2 && utf16.get(at + 1) == Some(&(b' ' as u16))).then_some(at)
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
/// Includes the clickable "+ Add task" action pill below the last line.
pub(crate) fn content_height_px(text: &str, dpi: u32) -> i32 {
    let lines = if text.trim().is_empty() { 1 } else { parse_lines(text).len().max(1) } as i32;
    to_px(PAD_Y_DIP * 2 + lines * LINE_H_DIP + ADD_BTN_GAP_DIP + ADD_BTN_H_DIP, dpi)
}

/// Body-local rectangle of the clickable "+ Add task" button.
pub(crate) fn add_task_rect(body: Rect, dpi: u32, scroll_px: i32, text: &str) -> Rect {
    let pad_x = to_px(PAD_X_DIP, dpi);
    let pad_y = to_px(PAD_Y_DIP, dpi);
    let line_h = to_px(LINE_H_DIP, dpi).max(1);
    let gap = to_px(ADD_BTN_GAP_DIP, dpi);
    let row_count = if text.trim().is_empty() { 1 } else { parse_lines(text).len().max(1) } as i32;
    let y0 = body.top + pad_y + row_count * line_h + gap - scroll_px;
    let x0 = body.left + pad_x;
    let max_w = (body.width() - pad_x * 2).max(40);
    let w = to_px(if crate::lang::polish() { 124 } else { ADD_BTN_W_DIP }, dpi).min(max_w);
    let h = to_px(ADD_BTN_H_DIP, dpi);
    Rect::new(x0, y0, x0 + w, y0 + h)
}

/// True when a body-local `point` hits the "+ Add task" button.
pub(crate) fn hit_add_task(
    body: Rect,
    dpi: u32,
    scroll_px: i32,
    text: &str,
    point: (i32, i32),
) -> bool {
    body.contains(point.0, point.1) && add_task_rect(body, dpi, scroll_px, text).contains(point.0, point.1)
}

/// Planned smart-Enter action inside the multiline note editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SmartEnter {
    /// Normal newline (do not intercept).
    PassThrough,
    /// Insert `\r\n` followed by `prefix` (always an unchecked checkbox) at the caret.
    ContinueTodo { prefix: String },
    /// Current line is an empty checklist prefix; clear `[line_start..line_end]` to exit checklist mode.
    ClearEmptyTodo { line_start: usize, line_end: usize },
}

/// Decide what a plain `Enter` press at UTF-16 offset `caret` inside `utf16` should do.
pub(crate) fn plan_smart_enter(utf16: &[u16], caret: usize) -> SmartEnter {
    let caret = caret.min(utf16.len());
    let (line_start, line_end) = line_range(utf16, caret);
    let line = String::from_utf16_lossy(&utf16[line_start..line_end]);
    if let Some((indent, _, rest)) = parse_box(&line) {
        let text_at = line_end - rest.encode_utf16().count();
        return if rest.trim().is_empty() {
            SmartEnter::ClearEmptyTodo { line_start, line_end }
        } else if caret < text_at {
            SmartEnter::PassThrough
        } else {
            SmartEnter::ContinueTodo { prefix: format!("{indent}{OPEN_BOX} ") }
        };
    }
    let indent_bytes = line.len() - line.trim_start().len();
    let indent = &line[..indent_bytes];
    let trimmed = &line[indent_bytes..];
    let (bullet, after_bullet) = if let Some(r) = trimmed.strip_prefix("- ") {
        ("- ", r)
    } else if let Some(r) = trimmed.strip_prefix("* ") {
        ("* ", r)
    } else {
        ("", trimmed)
    };
    let Some(after_box) = after_bullet
        .strip_prefix("[ ]")
        .or_else(|| after_bullet.strip_prefix("[x]"))
        .or_else(|| after_bullet.strip_prefix("[X]"))
    else {
        return SmartEnter::PassThrough;
    };
    let rest = after_box.strip_prefix(' ').unwrap_or(after_box);
    if rest.trim().is_empty() {
        return SmartEnter::ClearEmptyTodo { line_start, line_end };
    }
    let prefix_utf16 = indent.encode_utf16().count()
        + bullet.encode_utf16().count()
        + 3 // "[ ]"
        + usize::from(after_box.starts_with(' '));
    if caret < line_start + prefix_utf16 {
        return SmartEnter::PassThrough;
    }
    SmartEnter::ContinueTodo {
        prefix: format!("{indent}{bullet}[ ] "),
    }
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
    private: bool,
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
                color: Rgba { a: 150, ..text_color },
                align: Align::Left,
                shadow: None,
            };
            ctx.draw_text(
                crate::lang::tr("Double-click to write a note"),
                RectF::new(
                    body.left as f32 + pad_x,
                    body.top as f32 + pad_y,
                    (body.right as f32 - pad_x).max(body.left as f32 + pad_x + 1.0),
                    body.top as f32 + pad_y + line_h,
                ),
                &hint_style,
            )?;
            draw_add_task_button(ctx, add_task_rect(body, dpi, scroll_px, text), scale, text_color)?;
            return Ok(());
        }

        let base_font = 13.0 * scale;
        let heading_font = 14.0 * scale;
        let shadow = if text_color.r > 180 {
            Some(Rgba::new(0, 0, 0, 110))
        } else {
            None
        };

        for (i, line) in lines.iter().enumerate() {
            let y0 = body.top as f32 + pad_y + i as f32 * line_h - scroll_px as f32;
            let y1 = y0 + line_h;
            if y1 < body.top as f32 || y0 > body.bottom as f32 {
                continue;
            }
            let shown = if private { crate::privacy::mask(line.text.trim()) } else { line.text.to_string() };
            match line.kind {
                LineKind::Todo { checked } => {
                    let box_left = body.left as f32 + pad_x;
                    let box_top = y0 + (line_h - check_sz) * 0.5;
                    let box_r = RectF::new(box_left, box_top, box_left + check_sz, box_top + check_sz);
                    let rad = 5.0 * scale;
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
                        ctx.framed_rounded_rect(box_r, rad, scale, Rgba { a: 14, ..text_color }, Rgba { a: 150, ..text_color })?;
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
                    ctx.draw_text(&shown, tr, &st)?;
                    if checked && !private && !line.text.is_empty() {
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
                    ctx.draw_text(&shown, tr, &st)?;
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
                    ctx.draw_text(&shown, tr, &st)?;
                }
            }
        }
        let add_btn = add_task_rect(body, dpi, scroll_px, text);
        if add_btn.bottom >= body.top && add_btn.top <= body.bottom {
            draw_add_task_button(ctx, add_btn, scale, text_color)?;
        }
        Ok(())
    })
}

fn draw_add_task_button(ctx: &Ctx, r: Rect, scale: f32, text_color: Rgba) -> windows::core::Result<()> {
    let rf = RectF::new(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
    let label_style = TextStyle {
        family: style::FONT,
        size_px: 12.0 * scale,
        weight: 400,
        color: Rgba { a: 160, ..text_color },
        align: Align::Left,
        shadow: None,
    };
    // The plus lies where the boxes of the tasks are, the words under the text of the tasks.
    let gap = (CHECK_SZ_DIP as f32 + 8.0) * scale;
    let plus = TextStyle { size_px: 15.0 * scale, align: Align::Center, ..label_style };
    ctx.draw_text("+", RectF::new(rf.left, rf.top - scale, rf.left + CHECK_SZ_DIP as f32 * scale, rf.bottom - scale), &plus)?;
    ctx.draw_text(crate::lang::tr("Add task"), RectF::new(rf.left + gap, rf.top, rf.right.max(rf.left + gap), rf.bottom), &label_style)
}

unsafe extern "system" fn note_edit_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let ctrl_down = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
    let shift_down = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
    if matches!(msg, WM_KILLFOCUS | WM_DESTROY) {
        EAT_NEXT_CR.with(|c| c.set(false));
    }
    if msg == WM_KEYDOWN && wparam.0 == VK_RETURN.0 as usize && !ctrl_down && !shift_down {
        let (sel_start, sel_end) = edit_selection(hwnd);
        if sel_start == sel_end {
            match plan_smart_enter(&edit_text(hwnd), sel_start) {
                SmartEnter::ContinueTodo { prefix } => {
                    replace_in_edit(hwnd, sel_start, sel_end, &format!("\r\n{prefix}"));
                    EAT_NEXT_CR.with(|c| c.set(true));
                    return LRESULT(0);
                }
                SmartEnter::ClearEmptyTodo { line_start, line_end } => {
                    replace_in_edit(hwnd, line_start, line_end, "");
                    EAT_NEXT_CR.with(|c| c.set(true));
                    return LRESULT(0);
                }
                SmartEnter::PassThrough => {
                    EAT_NEXT_CR.with(|c| c.set(false));
                }
            }
        }
    }
    // A click on a checkbox ticks it and leaves the caret where it was.
    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
        let point = (lparam.0 as i16 as i32, (lparam.0 >> 16) as i16 as i32);
        if let Some((at, next)) = box_under(hwnd, point) {
            let (start, end) = edit_selection(hwnd);
            replace_in_edit(hwnd, at, at + 1, &next.to_string());
            unsafe { SendMessageW(hwnd, EM_SETSEL, WPARAM(start), LPARAM(end as isize)); }
            return LRESULT(0);
        }
    }
    if msg == WM_SETCURSOR && lparam.0 as u32 & 0xffff == HTCLIENT {
        let mut p = windows::Win32::Foundation::POINT::default();
        let known = unsafe { GetCursorPos(&mut p).is_ok() && windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut p).as_bool() };
        if known && box_under(hwnd, (p.x, p.y)).is_some() {
            unsafe { if let Ok(arrow) = LoadCursorW(None, IDC_ARROW) { SetCursor(arrow); } }
            return LRESULT(1);
        }
    }
    if msg == WM_CHAR && wparam.0 == 0x08 {
        let (start, end) = edit_selection(hwnd);
        if let Some(at) = (start == end).then(|| box_before(&edit_text(hwnd), start)).flatten() {
            replace_in_edit(hwnd, at, start, "");
            return LRESULT(0);
        }
    }
    let finish = match msg {
        // Esc keeps what was typed: Ctrl+Z brings the old text back, lost typing nothing does.
        WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => Some(true),
        WM_KEYDOWN if wparam.0 == VK_RETURN.0 as usize && ctrl_down => Some(true),
        WM_KILLFOCUS => Some(true),
        _ => None,
    };
    // Eat queued Ctrl+Enter (LF 0x0A / CR 0x0D with Ctrl), Esc (0x1B), and the CR belonging
    // to a SmartEnter press so they never insert a stray newline or beep inside the EDIT.
    if msg == WM_CHAR {
        let ch = wparam.0 as u32;
        if ch == 0x1B || ch == 0x0A || (ch == 0x0D && ctrl_down) {
            return LRESULT(0);
        }
        if ch == 0x0D && EAT_NEXT_CR.with(|c| c.replace(false)) {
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
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if msg == WM_CHAR && wparam.0 == b' ' as usize {
        let caret = edit_selection(hwnd).1;
        if let Some((start, shown)) = typed_box(&edit_text(hwnd), caret) { replace_in_edit(hwnd, start, caret, &shown); }
    }
    if matches!(msg, WM_CHAR | WM_KEYDOWN | WM_PASTE | WM_SETFONT | EM_REPLACESEL) { fit_scroll_bar(hwnd); }
    result
}

fn edit_text(hwnd: HWND) -> Vec<u16> {
    let len = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
    let mut buf = vec![0u16; len + 1];
    let got = unsafe { GetWindowTextW(hwnd, &mut buf) }.max(0) as usize;
    buf.truncate(got);
    buf
}

/// Selected UTF-16 range of the editor; both ends are the caret when nothing is selected.
fn edit_selection(hwnd: HWND) -> (usize, usize) {
    let (mut start, mut end) = (0u32, 0u32);
    unsafe { SendMessageW(hwnd, EM_GETSEL, WPARAM(&mut start as *mut u32 as usize), LPARAM(&mut end as *mut u32 as isize)); }
    (start as usize, end as usize)
}

fn replace_in_edit(hwnd: HWND, start: usize, end: usize, with: &str) {
    let with: Vec<u16> = with.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        SendMessageW(hwnd, EM_SETSEL, WPARAM(start), LPARAM(end as isize));
        SendMessageW(hwnd, EM_REPLACESEL, WPARAM(1), LPARAM(with.as_ptr() as isize));
    }
}

/// The checkbox under a client `point` of the editor, as [`box_on_line`].
fn box_under(hwnd: HWND, point: (i32, i32)) -> Option<(usize, char)> {
    let place = |at: usize| {
        let r = unsafe { SendMessageW(hwnd, EM_POSFROMCHAR, WPARAM(at), LPARAM(0)) }.0;
        (r != -1).then_some((r as i16 as i32, (r >> 16) as i16 as i32))
    };
    let packed = (point.1 as i16 as u16 as isize) << 16 | point.0 as i16 as u16 as isize;
    let near = unsafe { SendMessageW(hwnd, EM_CHARFROMPOS, WPARAM(0), LPARAM(packed)) }.0;
    if near == -1 { return None; }
    let (at, next) = box_on_line(&edit_text(hwnd), near as usize & 0xffff)?;
    let ((x0, y0), (x1, _)) = (place(at)?, place(at + 1)?);
    // boxes are about as high as they are wide; the first line is where `y0` is
    let height = (x1 - x0) * 3 / 2;
    ((x0 - 2..x1).contains(&point.0) && (y0..y0 + height).contains(&point.1)).then_some((at, next))
}

/// Show the scroll bar only while the text is longer than the editor.
fn fit_scroll_bar(hwnd: HWND) {
    unsafe {
        let mut client = windows::Win32::Foundation::RECT::default();
        if GetClientRect(hwnd, &mut client).is_err() { return; }
        let font = SendMessageW(hwnd, WM_GETFONT, WPARAM(0), LPARAM(0));
        let hdc = GetDC(hwnd);
        let old = SelectObject(hdc, HGDIOBJ(font.0 as *mut _));
        let mut metrics = TEXTMETRICW::default();
        let known = GetTextMetricsW(hdc, &mut metrics).as_bool();
        SelectObject(hdc, old);
        ReleaseDC(hwnd, hdc);
        if !known { return; }
        let lines = SendMessageW(hwnd, EM_GETLINECOUNT, WPARAM(0), LPARAM(0)).0 as i32;
        let needed = lines > client.bottom / metrics.tmHeight.max(1);
        let shown = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_VSCROLL.0 != 0;
        if needed != shown { let _ = ShowScrollBar(hwnd, SB_VERT, needed); }
    }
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
        self.start_note_edit_with_prefill(group_id, None);
    }

    fn start_note_edit_with_prefill(&mut self, group_id: u64, prefill: Option<String>) {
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
        if !text.trim().is_empty() && self.privacy_refuses("Turn off Privacy mode to edit notes") { return; }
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

        let initial_text = prefill.as_deref().unwrap_or(text.as_str());
        let crlf = to_editor(initial_text);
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
                // Segoe UI's letters plus both checkboxes; from Segoe UI the ticked one would be an emoji
                w!("Segoe UI Symbol"),
            )
        };
        unsafe {
            if light_text { let _ = SetWindowTheme(hwnd, w!("DarkMode_Explorer"), None); }
            SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            SendMessageW(hwnd, EM_SETLIMITTEXT, WPARAM(MAX_NOTE_CHARS), LPARAM(0));
            let len = crlf.encode_utf16().count();
            SendMessageW(hwnd, EM_SETSEL, WPARAM(len), LPARAM(len as isize));
            let _ = SetWindowSubclass(hwnd, Some(note_edit_subclass), SUBCLASS_ID, 0);
            fit_scroll_bar(hwnd);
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
            opened_with: crlf,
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
            Some(String::from_utf16_lossy(&edit_text(editor.hwnd))).filter(|shown| *shown != editor.opened_with).map(|shown| from_editor(&shown))
        } else {
            None
        };
        self.leave_edit(editor.hwnd, Some(group_id));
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

    /// True when a Corral-window-relative `point` hits the "+ Add task" pill inside a Note Corral.
    fn note_hit_add_task(&self, group_id: u64, point: (i32, i32)) -> bool {
        let Some(group) = self.layout.groups.iter().find(|g| g.id == group_id) else {
            return false;
        };
        let GroupContent::Notes { text } = &group.content else {
            return false;
        };
        let geo = self.group_geometry(group);
        if geo.rolled {
            return false;
        }
        let local_body = geo.body.offset(-geo.union.left, -geo.union.top);
        let scroll_px = to_px(group.scroll, geo.dpi);
        hit_add_task(local_body, geo.dpi, scroll_px, text, point)
    }

    /// True when `point` hits a single-click interactive control (checkbox or "+ Add task" button)
    /// so double-click leaves it alone instead of opening the editor.
    pub(super) fn note_hit_interactive(&self, group_id: u64, point: (i32, i32)) -> bool {
        self.note_checkbox_line(group_id, point).is_some() || self.note_hit_add_task(group_id, point)
    }

    /// Handle a single left-click in a Note Corral's body: toggle a checkbox or trigger "+ Add task".
    pub(super) fn click_note_body(&mut self, group_id: u64, point: (i32, i32)) -> bool {
        if self.layout.desktop_locked {
            return false;
        }
        if let Some(line_idx) = self.note_checkbox_line(group_id, point) {
            if self.privacy_refuses("Turn off Privacy mode to tick a task") { return true; }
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
            return true;
        }
        if self.note_hit_add_task(group_id, point) {
            self.add_note_checklist_item(group_id);
            return true;
        }
        false
    }

    pub(super) fn add_note_checklist_item(&mut self, group_id: u64) {
        if self.layout.desktop_locked {
            return;
        }
        // Save an open editor first: the template below starts from the stored text.
        self.finish_note_edit(true);
        let Some(old) = self.layout.groups.iter().find(|g| g.id == group_id).and_then(|g| {
            match &g.content {
                GroupContent::Notes { text } => Some(text.clone()),
                _ => None,
            }
        }) else {
            return;
        };
        let prefill = append_todo_template(&old);
        self.start_note_edit_with_prefill(group_id, Some(prefill));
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
            crate::lang::tr("Notes").to_string(),
            monitor.name,
            rect_dip,
            GroupContent::Notes {
                text: crate::lang::tr("- [ ] First task\n- [ ] Second task").to_string(),
            },
            None,
        );
        if let Some(g) = self.layout.groups.iter_mut().find(|g| g.id == id) {
            g.roll = RollState::Expanded;
        }
        self.make_room_on_range(id, self.pages.current);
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

    #[test]
    fn add_task_button_hit_tests_in_empty_and_populated_notes() {
        let body = Rect::new(0, 30, 300, 220);
        let r_empty = add_task_rect(body, 96, 0, "");
        assert!(hit_add_task(body, 96, 0, "", (r_empty.left + 10, r_empty.top + 10)));
        assert!(!hit_add_task(body, 96, 0, "", (r_empty.right + 20, r_empty.top + 10)));

        let two_lines = "- [ ] First\n- [ ] Second";
        let r_two = add_task_rect(body, 96, 0, two_lines);
        assert!(r_two.top > r_empty.top);
        assert!(hit_add_task(body, 96, 0, two_lines, (r_two.left + 10, r_two.top + 10)));
    }

    #[test]
    fn the_editor_shows_checkboxes_and_the_note_keeps_its_stored_form() {
        let stored = "# Today\n- [ ] milk\n  - [x] eggs\n\nplain [ ] text\n- [ ] ";
        let shown = to_editor(stored);
        assert_eq!(shown, "# Today\r\n\u{2610} milk\r\n  \u{2611} eggs\r\n\r\nplain [ ] text\r\n\u{2610} ");
        assert_eq!(from_editor(&shown), stored);
        // other spellings come back in the usual one
        assert_eq!(from_editor(&to_editor("* [X] a\n[ ] b\n[ ]c")), "- [x] a\n- [ ] b\n- [ ] c");
        assert_eq!(from_editor(&to_editor("")), "");
        // text typed in the stored form stays a checkbox
        assert_eq!(from_editor("- [ ] typed"), "- [ ] typed");
    }

    #[test]
    fn a_click_or_a_key_changes_one_checkbox() {
        let u = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let text = u("Title\r\n  \u{2610} milk\r\n\u{2611} eggs");
        assert_eq!(box_on_line(&text, 3), None);
        assert_eq!(box_on_line(&text, 7), Some((9, DONE_BOX)), "from the start of the line");
        assert_eq!(box_on_line(&text, 15), Some((9, DONE_BOX)), "from its end");
        assert_eq!(box_on_line(&text, text.len()), Some((17, OPEN_BOX)));
        assert_eq!(box_before(&text, 11), Some(9));
        assert_eq!(box_before(&text, 12), None);
        assert_eq!(box_before(&text, 10), None);
        for (typed, shown) in [("- [ ] ", "\u{2610} "), ("* [ ] ", "\u{2610} "), ("[] ", "\u{2610} "), ("- [x] ", "\u{2611} ")] {
            assert_eq!(typed_box(&u(typed), typed.len()), Some((0, shown.to_string())), "{typed}");
        }
        assert_eq!(typed_box(&u("a\r\n  [ ] "), 9), Some((5, "\u{2610} ".to_string())), "after the indent");
        for typed in ["- ", "see [ ] ", "[ ] a ", "\u{2610} "] { assert_eq!(typed_box(&u(typed), u(typed).len()), None, "{typed}"); }
    }

    #[test]
    fn smart_enter_works_with_the_shown_checkboxes() {
        let u = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let s = u("  \u{2611} done");
        assert_eq!(plan_smart_enter(&s, s.len()), SmartEnter::ContinueTodo { prefix: "  \u{2610} ".into() });
        assert_eq!(plan_smart_enter(&s, 2), SmartEnter::PassThrough, "in front of the box");
        let s = u("a\r\n\u{2610} ");
        assert_eq!(plan_smart_enter(&s, s.len()), SmartEnter::ClearEmptyTodo { line_start: 3, line_end: 5 });
    }

    #[test]
    fn smart_enter_continues_and_exits_checklists_cleanly() {
        let to_u16 = |s: &str| s.encode_utf16().collect::<Vec<u16>>();

        // End of a todo line continues with a fresh unchecked checkbox.
        let s = to_u16("- [ ] Buy milk");
        assert_eq!(
            plan_smart_enter(&s, s.len()),
            SmartEnter::ContinueTodo { prefix: "- [ ] ".into() }
        );

        // Checked indented bullet still continues with an unchecked checkbox keeping indent + bullet.
        let s2 = to_u16("  * [x] Done task");
        assert_eq!(
            plan_smart_enter(&s2, s2.len()),
            SmartEnter::ContinueTodo { prefix: "  * [ ] ".into() }
        );

        // Pressing Enter on an empty checklist line clears the prefix to exit checklist mode.
        let s3 = to_u16("- [ ] Buy milk\r\n- [ ] ");
        let line2_start = "- [ ] Buy milk\r\n".encode_utf16().count();
        assert_eq!(
            plan_smart_enter(&s3, s3.len()),
            SmartEnter::ClearEmptyTodo { line_start: line2_start, line_end: s3.len() }
        );

        // Plain lines, headings, and caret before the prefix pass through unchanged.
        let plain = to_u16("# Heading\r\nJust a note");
        assert_eq!(plan_smart_enter(&plain, plain.len()), SmartEnter::PassThrough);
        assert_eq!(plan_smart_enter(&s, 2), SmartEnter::PassThrough);
    }
}
