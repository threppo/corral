//! Range names in the menus (named-ranges-spec 3): the "Ranges" submenu of the desktop and tray menus, "Move
//! to Range" of Corrals and Gates, and the name dialog.

use super::{APP, App, log};
use crate::dialog::{self, Action, DialogSpec, Field};
use crate::pages::MAX_RANGES;
use crate::tabs;
use crate::range_names::{self, MAX_NAME_CHARS, NameError};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

/// Posted to the message window: show the name dialog (wparam 1 = a new Range, lparam = window that gets the
/// focus back).
pub(super) const WM_NAME_RANGE: u32 = WM_APP + 0x26;
/// The name dialog is open: one at a time, and Ranges keep their numbers until it closes.
static NAMING: AtomicBool = AtomicBool::new(false);

pub(super) fn naming() -> bool {
    NAMING.load(Ordering::Relaxed)
}

/// What the open dialog is about.
struct Ask {
    new: bool,
    number: i32,
    label: String,
    /// `State::replaced` when the dialog opened.
    replaced: u32,
}

/// Runs from `window_proc`. No `APP` borrow crosses the modal loop, so the desktop keeps responding.
pub(super) fn dispatch(new: bool, back: HWND) {
    let start = APP.with(|cell| {
        let guard = cell.try_borrow().ok()?;
        let app = guard.as_ref()?;
        let number = app.pages.current;
        let value = if new { "" } else { app.layout.range_name(number).unwrap_or_default() }.to_string();
        Some((Ask { new, number, label: app.layout.range_label(number), replaced: app.pages.replaced }, value, app.preview_host.unwrap_or_default()))
    });
    if let Some((ask, mut value, owner)) = start {
        let mut error = None;
        loop {
            let answer = dialog::show(owner, dialog::system_light(), name_spec(new, &ask.label, &value, error));
            if answer.action != Action::Primary { break; }
            value = answer.text;
            let used = APP.with(|cell| match cell.try_borrow_mut() {
                Ok(mut guard) => guard.as_mut().map_or(Ok(()), |app| app.apply_range_name(&ask, &value)),
                Err(_) => Ok(()),
            });
            match used {
                Ok(()) => break,
                Err(e) => error = Some(e),
            }
        }
        if !back.is_invalid() {
            unsafe { let _ = SetForegroundWindow(back); }
        }
    }
    NAMING.store(false, Ordering::Relaxed);
}

/// Command ids one Ranges submenu takes, counted from the base its menu gives it.
pub(super) const RANGE_COMMANDS: usize = 0x20;
const SETTINGS: usize = 0x1D;
const NEW: usize = 0x1E;
const RENAME: usize = 0x1F;
/// "Move to Range" commands of the Corral and Gate menus (`group_menu.rs` ends at 0x54F).
const MOVE_FIRST: usize = 0x560;
/// Ranges a menu can list. Corral makes at most `MAX_RANGES`; older layouts may have a few more.
const LISTED: i32 = SETTINGS as i32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Switch(i32),
    New,
    Rename,
    Settings,
}

fn command(offset: usize) -> Option<Command> {
    match offset {
        NEW => Some(Command::New),
        RENAME => Some(Command::Rename),
        SETTINGS => Some(Command::Settings),
        n if n < SETTINGS => Some(Command::Switch(n as i32)),
        _ => None,
    }
}

pub(super) fn menu_text(label: &str) -> HSTRING {
    HSTRING::from(label.replace('&', "&&"))
}

pub(crate) fn name_spec(new: bool, label: &str, value: &str, error: Option<NameError>) -> DialogSpec {
    let mut spec = if new {
        DialogSpec::new("New Range", "", "Create")
    } else {
        DialogSpec::new(format!("Rename {label}"), "", "Save")
    };
    spec.field = Some(Field {
        label: String::new(),
        value: value.into(),
        hint: match error {
            Some(e) => super::range_keys::name_error(e),
            None if new => "For example Gaming or Work.",
            None => "Leave it empty to remove the name.",
        }.into(),
        required: new,
        max_chars: MAX_NAME_CHARS,
    });
    spec
}

impl App {
    /// Append "Ranges >" to a desktop or tray menu. Ids run from `base` for `RANGE_COMMANDS`.
    pub(super) fn append_ranges_menu(&self, menu: HMENU, base: usize) {
        if !self.settings.swipe_enabled || self.settings.disabled { return; }
        let count = self.pages_count();
        unsafe {
            let Ok(sub) = CreatePopupMenu() else { return };
            for n in 0..count.min(LISTED) {
                let mut text = self.layout.range_label(n);
                if let Some(c) = self.layout.ranges.iter().find(|r| r.number == n).and_then(|r| r.shortcut).and_then(range_names::combo) {
                    text += &format!("\t{}", range_names::shortcut_label(c).replace(' ', ""));
                }
                let _ = AppendMenuW(sub, MF_STRING, base + n as usize, &menu_text(&text));
            }
            if self.pages.current < LISTED {
                let id = (base + self.pages.current as usize) as u32;
                let _ = CheckMenuRadioItem(sub, id, id, id, MF_BYCOMMAND.0);
            }
            let _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
            if !self.layout.desktop_locked {
                let full = if count >= MAX_RANGES { MF_GRAYED } else { MF_STRING };
                let _ = AppendMenuW(sub, MF_STRING | full, base + NEW, w!("New Range..."));
                let _ = AppendMenuW(sub, MF_STRING, base + RENAME, w!("Rename this Range..."));
            }
            let _ = AppendMenuW(sub, MF_STRING, base + SETTINGS, w!("Range settings"));
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Ranges"));
        }
    }

    /// Run a choice of [`App::append_ranges_menu`]; `offset` = id - base.
    pub(super) fn ranges_menu_command(&mut self, offset: usize, owner: HWND) {
        match command(offset) {
            Some(Command::Switch(n)) => self.page_to(n),
            Some(Command::New) => self.open_name_dialog(true, owner),
            Some(Command::Rename) => self.open_name_dialog(false, owner),
            Some(Command::Settings) => self.open_settings_page(Some("Ranges")),
            None => {}
        }
    }

    /// Ask for a name through a posted message, so the dialog runs without the `APP` borrow of the menu.
    fn open_name_dialog(&mut self, new: bool, back: HWND) {
        if self.layout.desktop_locked || NAMING.load(Ordering::Relaxed) || (new && self.pages_count() >= MAX_RANGES) { return; }
        self.page_finish_motion();
        self.peek_exit(super::peek::Cause::Settings); // Glance keeps the Corrals above the dialog
        let sent = unsafe { PostMessageW(self.message_window, WM_NAME_RANGE, WPARAM(usize::from(new)), LPARAM(back.0 as isize)) };
        NAMING.store(sent.is_ok(), Ordering::Relaxed);
    }

    /// Use the answer. The layout can have changed while the dialog was open (undo, a restored backup): then
    /// the Range asked about is gone and nothing happens.
    fn apply_range_name(&mut self, ask: &Ask, text: &str) -> Result<(), NameError> {
        let count = self.pages_count();
        let number = if ask.new { count } else { ask.number };
        let valid = if ask.new { count < MAX_RANGES } else { number < count && self.pages.replaced == ask.replaced };
        if !valid || self.layout.desktop_locked || !self.settings.swipe_enabled { return Ok(()); }
        let mut ranges = self.layout.ranges.clone();
        if !range_names::set_name(&mut ranges, number, text)? { return Ok(()); }
        self.commit_ranges(if ask.new { "New Range" } else { "Edit Range" }, ranges);
        if ask.new { self.page_to(number); } else if number == self.pages.current { self.dots_show(number); }
        Ok(())
    }

    /// Append "Move to Range >" to a Corral's or Gate's menu, when there is a choice.
    pub(super) fn append_move_to_range_menu(&self, menu: HMENU, id: u64) {
        let count = self.pages_count();
        if !self.settings.swipe_enabled || count < 2 || self.layout.desktop_locked { return; }
        let Some(group) = self.layout.groups.iter().find(|g| g.id == id) else { return };
        unsafe {
            let Ok(sub) = CreatePopupMenu() else { return };
            for n in 0..count.min(LISTED) {
                let _ = AppendMenuW(sub, MF_STRING, MOVE_FIRST + n as usize, &menu_text(&self.layout.range_label(n)));
            }
            if !group.all_pages && (0..count.min(LISTED)).contains(&group.swipe_index) {
                let item = (MOVE_FIRST + group.swipe_index as usize) as u32;
                let _ = CheckMenuRadioItem(sub, item, item, item, MF_BYCOMMAND.0);
            }
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Move to Range"));
        }
    }

    /// Run a choice of [`App::append_move_to_range_menu`]; false when `choice` is another command.
    pub(super) fn move_to_range_command(&mut self, id: u64, choice: usize) -> bool {
        let Some(target) = choice.checked_sub(MOVE_FIRST).filter(|n| *n < LISTED as usize).map(|n| n as i32) else { return false };
        // a tab set is one item: the shown tab speaks for all of them (tabs-spec 2.3)
        let id = tabs::collect(&self.layout.groups, id).map_or(id, |v| v.active);
        if target >= self.pages_count() || self.layout.desktop_locked { return true; }
        let before = self.layout_to_save().into_owned();
        let Some(group) = self.layout.group_mut(id) else { return true };
        if !group.move_to_range(target) { return true; }
        let _ = self.layout.sync_tab_common(id);
        self.undo.push_before("Move to Range", before);
        log(&format!("group {id}: moved to range {target}"));
        self.record_desk_edit();
        self.save();
        self.page_refresh();
        // The Corral is on another Range now and its window hidden. Without this the keyboard goes to the next
        // window, and Ctrl+Z pressed to undo the move would undo a file operation in Explorer instead.
        if self.layout.groups.iter().any(|g| g.id == id && !self.page_group_visible(g)) { self.peek_set_focus(self.surface_hwnd); }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_offsets_name_one_command_each() {
        assert_eq!(command(0), Some(Command::Switch(0)));
        assert_eq!(command(0x1C), Some(Command::Switch(0x1C)));
        assert_eq!(command(SETTINGS), Some(Command::Settings));
        assert_eq!((command(NEW), command(RENAME)), (Some(Command::New), Some(Command::Rename)));
        assert_eq!(command(RANGE_COMMANDS), None);
        assert!(LISTED >= MAX_RANGES);
    }

    #[test]
    fn ampersands_in_names_are_shown_not_underlined() {
        assert_eq!(menu_text("Work & play").to_string(), "Work && play");
    }

    #[test]
    fn a_new_range_needs_a_name_and_a_rename_may_clear_it() {
        assert!(name_spec(true, "Range 3", "", None).field.unwrap().required);
        let rename = name_spec(false, "Gaming", "Gaming", Some(NameError::Taken));
        assert_eq!(rename.title, "Rename Gaming");
        let field = rename.field.unwrap();
        assert!(!field.required);
        assert_eq!(field.hint, "Another Range already has that name.");
    }
}
