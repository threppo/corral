//! "Show a Range when this opens" in the menu of program and game icons (named-ranges-spec 11).

use super::range_menu::{Link, menu_text};
use super::{App, log};
use crate::pages::MAX_RANGES;
use crate::range_names::{self, AppError, MAX_APPS, NamedRange};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

/// Command ids the submenu takes, counted from the base the item menu gives it.
pub(super) const COMMANDS: usize = 0x20;
const NEW: usize = 0x1E;
const NONE: usize = 0x1F;
const LISTED: i32 = NEW as i32;

/// Whether a program of that name lies in the game folder `entry`.
fn inside(entry: &str) -> impl Fn(&str) -> bool + '_ {
    move |exe| entry.ends_with('\\') && std::path::Path::new(entry).join(exe).is_file()
}

fn linked(ranges: &[NamedRange], entry: &str) -> Option<i32> {
    range_names::linked(ranges, entry, &inside(entry))
}

/// Link every entry to Range `to`. `Ok(false)` = nothing changed; after an error `ranges` is unusable.
pub(super) fn link_all(ranges: &mut [NamedRange], entries: &[String], to: Option<i32>) -> Result<bool, AppError> {
    let mut changed = false;
    for entry in entries { changed |= range_names::link(ranges, entry, &inside(entry), to)?; }
    Ok(changed)
}

impl App {
    /// The app-list entries behind the icons, when their menu can offer the choice. Icons that open no program are
    /// left out.
    pub(super) fn item_range_entries(&self, paths: &[String]) -> Vec<String> {
        if !self.settings.swipe_enabled || self.settings.disabled || self.layout.desktop_locked { return Vec::new(); }
        let mut entries: Vec<String> = Vec::new();
        for entry in paths.iter().filter_map(|p| crate::item_app::entry_of(p)) {
            if !entries.iter().any(|e| e.eq_ignore_ascii_case(&entry)) { entries.push(entry); }
            if entries.len() > MAX_APPS { return Vec::new(); }
        }
        entries
    }

    pub(super) fn append_item_range_menu(&self, menu: HMENU, base: usize, entries: &[String]) {
        let count = self.pages_count();
        let now: Vec<Option<i32>> = entries.iter().map(|e| linked(&self.layout.ranges, e)).collect();
        unsafe {
            let Ok(sub) = CreatePopupMenu() else { return };
            let _ = AppendMenuW(sub, MF_STRING, base + NONE, &crate::lang::w("No Range"));
            for n in 0..count.min(LISTED) {
                let range = self.layout.ranges.iter().find(|r| r.number == n);
                let mut text = self.layout.range_label(n);
                if range.is_none() { text += "..."; } // it asks for a name first
                let new = now.iter().filter(|l| **l != Some(n)).count();
                let full = range.is_some_and(|r| r.apps.len() + new > MAX_APPS);
                let _ = AppendMenuW(sub, if full { MF_STRING | MF_GRAYED } else { MF_STRING }, base + n as usize, &menu_text(&text));
            }
            // icons of different Ranges: none is marked
            if let Some(first) = now.first().filter(|f| now.iter().all(|l| l == *f) && f.is_none_or(|n| n < count.min(LISTED))) {
                let id = (base + first.map_or(NONE, |n| n as usize)) as u32;
                let _ = CheckMenuRadioItem(sub, id, id, id, MF_BYCOMMAND.0);
            }
            let _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
            let flags = if count >= MAX_RANGES { MF_STRING | MF_GRAYED } else { MF_STRING };
            let _ = AppendMenuW(sub, flags, base + NEW, &crate::lang::w("New Range..."));
            let text = if entries.len() == 1 { &crate::lang::w("Show a Range when this opens") } else { &crate::lang::w("Show a Range when one of these opens") };
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, text);
        }
    }

    /// Run a choice of [`App::append_item_range_menu`]; `offset` = id - base, `name` = what the icon is called.
    pub(super) fn item_range_command(&mut self, offset: usize, entries: Vec<String>, name: &str, owner: HWND) {
        if self.layout.desktop_locked { return; }
        let name = if entries.len() == 1 { name.to_string() } else { crate::trf!("one of these {} apps", entries.len()) };
        match offset {
            NONE => self.link_apps(&entries, None),
            NEW => self.open_name_dialog(true, None, Some(Link { entries, name, number: 0 }), owner),
            n if (n as i32) < self.pages_count().min(LISTED) => {
                let number = n as i32;
                if self.layout.range_name(number).is_some() { self.link_apps(&entries, Some(number)); }
                else { self.open_name_dialog(false, None, Some(Link { entries, name, number }), owner); }
            }
            _ => {}
        }
    }

    fn link_apps(&mut self, entries: &[String], to: Option<i32>) {
        let mut ranges = self.layout.ranges.clone();
        match link_all(&mut ranges, entries, to) {
            Ok(true) => self.commit_ranges(crate::lang::tr("Link app to Range"), ranges),
            Ok(false) => {}
            Err(e) => log(&format!("ranges: apps not linked: {e:?}")),
        }
    }
}
