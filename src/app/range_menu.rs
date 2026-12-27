//! Range names in the menus (named-ranges-spec 3): the "Ranges" submenu of the desktop and tray menus, "Move
//! to Range" of Corrals and Gates, and the name dialog.

use super::{APP, App, log};
use crate::dialog::{self, Action, DialogSpec, Field};
use crate::pages::MAX_RANGES;
use crate::tabs;
use crate::range_names::{self, MAX_NAME_CHARS, NameError};
use crate::geometry::{Rect, to_px};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR};

/// Posted to the message window: show the name dialog (wparam 1 = a new Range, lparam = window that gets the
/// focus back).
pub(super) const WM_NAME_RANGE: u32 = WM_APP + 0x26;
/// The name dialog is open: one at a time, and Ranges keep their numbers until it closes.
static NAMING: AtomicBool = AtomicBool::new(false);
/// Corral that moves to the Range the open dialog makes ("New Range..." under Move to Range), 0 = none.
static MOVING: AtomicU64 = AtomicU64::new(0);
/// The app the open dialog links to the Range it names.
static LINKING: Mutex<Option<Link>> = Mutex::new(None);

/// A program or game to link to a Range that needs a name first.
pub(super) struct Link {
    /// As in a Range's app list.
    pub entries: Vec<String>,
    /// What the icon is called, or "one of these 5 apps".
    pub name: String,
    /// The Range, unless it is a new one.
    pub number: i32,
}

pub(super) fn naming() -> bool {
    NAMING.load(Ordering::Relaxed)
}

/// What the open dialog is about.
struct Ask {
    new: bool,
    /// This Corral goes to the new Range.
    moving: Option<u64>,
    link: Option<Link>,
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
        let link = LINKING.lock().ok().and_then(|mut l| l.take());
        let number = link.as_ref().map_or(app.pages.current, |l| l.number);
        let value = if new { "" } else { app.layout.range_name(number).unwrap_or_default() }.to_string();
        Some((Ask { new, moving: Some(MOVING.load(Ordering::Relaxed)).filter(|id| new && *id != 0), link, number, label: app.layout.range_label(number), replaced: app.pages.replaced }, value, app.preview_host.unwrap_or_default()))
    });
    if let Some((ask, mut value, owner)) = start {
        let mut error = None;
        loop {
            let answer = dialog::show(owner, dialog::system_light(), {
                let mut spec = name_spec(new, &ask.label, &value, error);
                if let Some(link) = &ask.link { for_link(&mut spec, &link.name, &ask.label, new, error.is_some()); }
                spec
            });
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
const MOVE_NEW: usize = MOVE_FIRST + NEW;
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
        DialogSpec::new(crate::lang::tr("New Range"), "", crate::lang::tr("Create"))
    } else {
        DialogSpec::new(crate::trf!("Rename {}", label), "", crate::lang::tr("Save"))
    };
    spec.field = Some(Field {
        label: String::new(),
        value: value.into(),
        hint: match error {
            Some(e) => super::range_keys::name_error(e),
            None if new => crate::lang::tr("For example Gaming or Work."),
            None => crate::lang::tr("Leave it empty to remove the name."),
        }.into(),
        required: new,
        max_chars: MAX_NAME_CHARS,
    });
    spec
}

/// The name dialog when the Range gets its name so that an app can show it.
fn for_link(spec: &mut DialogSpec, app: &str, label: &str, new: bool, error: bool) {
    if !new { spec.title = crate::trf!("Name {}", label); }
    spec.body = crate::trf!("It shows when {} opens.", app);
    if let Some(field) = &mut spec.field {
        field.required = true;
        if !error { field.hint = crate::lang::tr("For example Gaming or Work.").into(); }
    }
}

/// Shortest move that puts `me` on a free part of `work`, at least `gap` from the rectangles in its way.
/// `None` = `me` is free already, or there is no room for it. Overlaps up to `slack` do not count.
pub(super) fn free_spot(me: Rect, work: Rect, others: &[Rect], gap: i32, slack: i32) -> Option<(i32, i32)> {
    let taken = |r: Rect| others.iter().any(|o| {
        r.right.min(o.right) - r.left.max(o.left) > slack && r.bottom.min(o.bottom) - r.top.max(o.top) > slack
    });
    if !taken(me) { return None; }
    let (w, h) = (me.width(), me.height());
    let mut xs = vec![me.left, work.left + gap, work.right - gap - w];
    let mut ys = vec![me.top, work.top + gap, work.bottom - gap - h];
    for o in others {
        xs.extend([o.right + gap, o.left - gap - w]);
        ys.extend([o.bottom + gap, o.top - gap - h]);
    }
    // on an axis that does not change, a Corral may stay as far over the edge as it was
    xs.retain(|&x| x == me.left || (x >= work.left && x + w <= work.right));
    ys.retain(|&y| y == me.top || (y >= work.top && y + h <= work.bottom));
    // icons lie in rows and columns: most of these places are the same
    let mut seen = std::collections::HashSet::new();
    xs.retain(|&x| seen.insert(x));
    seen.clear();
    ys.retain(|&y| seen.insert(y));
    xs.iter().flat_map(|&x| ys.iter().map(move |&y| (x - me.left, y - me.top)))
        .filter(|&(dx, dy)| !taken(me.offset(dx, dy)))
        .min_by_key(|&(dx, dy)| (dx as i64).pow(2) + (dy as i64).pow(2))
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
                let _ = AppendMenuW(sub, MF_STRING | full, base + NEW, &crate::lang::w("New Range..."));
                let _ = AppendMenuW(sub, MF_STRING, base + RENAME, &crate::lang::w("Rename this Range..."));
            }
            let _ = AppendMenuW(sub, MF_STRING, base + SETTINGS, &crate::lang::w("Range settings"));
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, &crate::lang::w("Ranges"));
        }
    }

    /// Run a choice of [`App::append_ranges_menu`]; `offset` = id - base.
    pub(super) fn ranges_menu_command(&mut self, offset: usize, owner: HWND) {
        match command(offset) {
            Some(Command::Switch(n)) => self.page_to(n),
            Some(Command::New) => self.open_name_dialog(true, None, None, owner),
            Some(Command::Rename) => self.open_name_dialog(false, None, None, owner),
            Some(Command::Settings) => self.open_settings_page(Some("Ranges")),
            None => {}
        }
    }

    /// Ask for a name through a posted message, so the dialog runs without the `APP` borrow of the menu.
    pub(super) fn open_name_dialog(&mut self, new: bool, moving: Option<u64>, link: Option<Link>, back: HWND) {
        if self.layout.desktop_locked || NAMING.load(Ordering::Relaxed) || (new && self.pages_count() >= MAX_RANGES) { return; }
        self.page_finish_motion();
        self.peek_exit(super::peek::Cause::Settings); // Glance keeps the Corrals above the dialog
        MOVING.store(moving.unwrap_or(0), Ordering::Relaxed);
        if let Ok(mut l) = LINKING.lock() { *l = link; }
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
        if let Some(link) = &ask.link {
            // the desktop stays where it is: the Range shows when the app opens
            if let Err(e) = super::item_range::link_all(&mut ranges, &link.entries, Some(number)) { log(&format!("ranges: apps not linked: {e:?}")); }
            self.commit_ranges(crate::lang::tr("Link app to Range"), ranges);
            return Ok(());
        }
        if let Some(id) = ask.moving.filter(|id| self.layout.groups.iter().any(|g| g.id == *id)) {
            // one undo step for the new Range and the move
            self.commit_ranges(crate::lang::tr("Move to new Range"), ranges);
            self.put_on_range(id, number);
            return Ok(());
        }
        self.commit_ranges(if ask.new { crate::lang::tr("New Range") } else { crate::lang::tr("Edit Range") }, ranges);
        if ask.new { self.page_to(number); } else if number == self.pages.current { self.dots_show(number); }
        Ok(())
    }

    /// Append "Move to Range >" to a Corral's or Gate's menu: the Ranges, a new one, and `every` = "Show on every
    /// Range" when that is offered.
    pub(super) fn append_move_to_range_menu(&self, menu: HMENU, id: u64, every: Option<bool>) {
        let count = self.pages_count();
        let Some(group) = self.layout.groups.iter().find(|g| g.id == id) else { return };
        let movable = self.settings.swipe_enabled && !self.layout.desktop_locked;
        if !movable && every.is_none() { return; }
        unsafe {
            let Ok(sub) = CreatePopupMenu() else { return };
            if movable {
                if count > 1 {
                    for n in 0..count.min(LISTED) {
                        let _ = AppendMenuW(sub, MF_STRING, MOVE_FIRST + n as usize, &menu_text(&self.layout.range_label(n)));
                    }
                    if !group.all_pages && (0..count.min(LISTED)).contains(&group.swipe_index) {
                        let item = (MOVE_FIRST + group.swipe_index as usize) as u32;
                        let _ = CheckMenuRadioItem(sub, item, item, item, MF_BYCOMMAND.0);
                    }
                    let _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
                }
                let full = if count >= MAX_RANGES { MF_GRAYED } else { MF_STRING };
                let _ = AppendMenuW(sub, MF_STRING | full, MOVE_NEW, &crate::lang::w("New Range..."));
            }
            if let Some(checked) = every {
                let flags = if checked { MF_STRING | MF_CHECKED } else { MF_STRING };
                let id = super::group_menu::MENU_BASE + super::group_menu::corral_cmd::ALL_PAGES as usize;
                let _ = AppendMenuW(sub, flags, id, &crate::lang::w("Show on every Range"));
            }
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, &crate::lang::w("Move to Range"));
        }
    }

    /// Run a choice of [`App::append_move_to_range_menu`]; false when `choice` is another command.
    pub(super) fn move_to_range_command(&mut self, id: u64, choice: usize) -> bool {
        // a tab set is one item: the shown tab speaks for all of them (tabs-spec 2.3)
        let shown = tabs::collect(&self.layout.groups, id).map_or(id, |v| v.active);
        if choice == MOVE_NEW {
            // the Corral's window hides with the move, so the desktop gets the keyboard
            self.open_name_dialog(true, Some(shown), None, self.surface_hwnd);
            return true;
        }
        let Some(target) = choice.checked_sub(MOVE_FIRST).filter(|n| *n < LISTED as usize).map(|n| n as i32) else { return false };
        if target >= self.pages_count() || self.layout.desktop_locked { return true; }
        let Some(group) = self.layout.groups.iter().find(|g| g.id == shown) else { return true };
        if !group.all_pages && group.swipe_index == target { return true; }
        self.push_undo_before(crate::lang::tr("Move to Range"));
        self.put_on_range(shown, target);
        true
    }

    /// Move Corral `id` (the shown tab of a set) to Range `target`, to a free spot when others are in its place
    /// there. The caller made the undo step.
    fn put_on_range(&mut self, id: u64, target: i32) {
        let Some(group) = self.layout.group_mut(id) else { return };
        group.move_to_range(target);
        let _ = self.layout.sync_tab_common(id);
        self.make_room_on_range(id, target);
        log(&format!("group {id}: moved to range {target}"));
        self.record_desk_edit();
        self.save();
        self.page_refresh();
        // The Corral is on another Range now and its window hidden. Without this the keyboard goes to the next
        // window, and Ctrl+Z pressed to undo the move would undo a file operation in Explorer instead.
        if self.layout.groups.iter().any(|g| g.id == id && !self.page_group_visible(g)) { self.peek_set_focus(self.surface_hwnd); }
    }

    /// What Corral `g` covers when it is open: body and title strip, in parent-client pixels.
    pub(super) fn open_rect(&self, g: &crate::model::Group) -> Rect {
        let geo = self.group_geometry(g);
        let strip = geo.metrics.title_h + geo.metrics.gap;
        let r = geo.full_body;
        if geo.below { Rect { bottom: r.bottom + strip, ..r } } else { Rect { top: r.top - strip, ..r } }
    }

    pub(super) fn make_room_on_range(&mut self, id: u64, target: i32) {
        let Some(group) = self.layout.groups.iter().find(|g| g.id == id) else { return };
        if group.dock_edge().is_some() { return; } // its place is the screen edge
        let own = tabs::collect(&self.layout.groups, id).map_or_else(|| vec![id], |v| v.members);
        let others: Vec<Rect> = self.layout.groups.iter()
            .filter(|g| !own.contains(&g.id) && tabs::body_visible(&self.layout.groups, g))
            .filter(|g| crate::pages::group_visible(self.settings.swipe_enabled, g.swipe_index, g.all_pages, target))
            .map(|g| self.open_rect(g)).collect();
        let Some(work) = self.monitor_for(&group.monitor).map(|m| m.work) else { return };
        let (ox, oy) = self.origin();
        let dpi = self.group_dpi(id);
        let gap = self.snap_settings().gap_px(dpi).max(to_px(8, dpi));
        let Some((dx, dy)) = free_spot(self.open_rect(group), work.offset(-ox, -oy), &others, gap, to_px(4, dpi)) else { return };
        let Some(body) = self.requested_body(group) else { return };
        let Some(moved) = crate::dpi_transition::RequestedBody::from_physical(body.physical().offset(dx, dy)) else { return };
        self.apply_body_placement(id, moved);
        log(&format!("group {id}: moved by {dx},{dy} to a free spot on range {target}"));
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
        assert!(MOVE_NEW >= MOVE_FIRST + LISTED as usize);
    }

    #[test]
    fn a_corral_moves_as_little_as_needed_to_a_free_spot() {
        let work = Rect::new(0, 0, 1000, 800);
        let me = Rect::new(100, 100, 400, 300);
        assert_eq!(free_spot(me, work, &[], 10, 4), None);
        assert_eq!(free_spot(me, work, &[Rect::new(400, 100, 700, 300)], 10, 4), None, "side by side is free");
        assert_eq!(free_spot(me, work, &[Rect::new(397, 100, 700, 300)], 10, 4), None, "a few pixels do not matter");
        // the same place is taken: below is the shortest way
        assert_eq!(free_spot(me, work, &[me], 10, 4), Some((0, 210)));
        // below is taken too: to the right
        assert_eq!(free_spot(me, work, &[me, Rect::new(100, 310, 400, 800)], 10, 4), Some((310, 0)));
        // between two others that leave exactly enough room
        let row = [me, Rect::new(0, 310, 1000, 800), Rect::new(720, 0, 1000, 300)];
        assert_eq!(free_spot(me, work, &row, 10, 4), Some((310, 0)));
        // no room at all: it stays where it is
        assert_eq!(free_spot(me, work, &[work], 10, 4), None);
        // whatever it finds is inside the work area and free
        let many: Vec<Rect> = (0..6).map(|i| Rect::new(i * 160, i * 100, i * 160 + 200, i * 100 + 160)).collect();
        let (dx, dy) = free_spot(me, work, &many, 10, 4).unwrap();
        let r = me.offset(dx, dy);
        assert!(r.left >= 0 && r.top >= 0 && r.right <= 1000 && r.bottom <= 800);
        assert!(many.iter().all(|o| r.overlap_area(o) == 0));
    }

    #[test]
    fn ampersands_in_names_are_shown_not_underlined() {
        assert_eq!(menu_text("Work & play").to_string(), "Work && play");
    }

    #[test]
    fn a_new_range_needs_a_name_and_a_rename_may_clear_it() {
        assert!(name_spec(true, "Range 3", "", None).field.unwrap().required);
        let mut link = name_spec(false, "Range 1", "", None);
        for_link(&mut link, "Some Game", "Range 1", false, false);
        assert_eq!((link.title.as_str(), link.body.as_str(), link.field.unwrap().required), ("Name Range 1", "It shows when Some Game opens.", true));
        let rename = name_spec(false, "Gaming", "Gaming", Some(NameError::Taken));
        assert_eq!(rename.title, "Rename Gaming");
        let field = rename.field.unwrap();
        assert!(!field.required);
        assert_eq!(field.hint, "Another Range already has that name.");
    }
}
