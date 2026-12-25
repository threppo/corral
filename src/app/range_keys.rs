//! Global shortcuts of named Ranges (named-ranges-spec 4), and the edits Settings asks for.

use super::{App, Drag, log};
use crate::desk_setup::RangeEdit;
use crate::peek_keys::{Combo, Config, MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_WIN};
use crate::range_names::{self, AppError, NameError, ShortcutError};
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse as kb;

/// Hotkey ids on the message window: this one tests a combination, the ones above belong to `State::keys`.
const PROBE_ID: i32 = 0xFF;
const FIRST_ID: i32 = 0x100;

/// Ranges (bit = number) whose shortcut another program holds. Read by the Settings query without `APP`.
static BLOCKED: AtomicU32 = AtomicU32::new(0);

pub(super) fn blocked() -> u32 {
    BLOCKED.load(Ordering::Relaxed)
}

/// A shortcut Corral asked Windows for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Key {
    pub(super) shortcut: u32,
    pub(super) held: bool,
}

fn register(hwnd: HWND, id: i32, combo: Combo) -> bool {
    let mut mods = kb::MOD_NOREPEAT;
    for (bit, flag) in [(MOD_WIN, kb::MOD_WIN), (MOD_SHIFT, kb::MOD_SHIFT), (MOD_CTRL, kb::MOD_CONTROL), (MOD_ALT, kb::MOD_ALT)] {
        if combo.mods & bit != 0 { mods |= flag; }
    }
    unsafe { kb::RegisterHotKey(hwnd, id, mods, combo.key) }.is_ok()
}

fn unregister(hwnd: HWND, id: i32) {
    unsafe { let _ = kb::UnregisterHotKey(hwnd, id); }
}

/// The shortcuts to hold: none while Ranges or Corral is off.
fn wanted(ranges: &[range_names::NamedRange], on: bool) -> Vec<u32> {
    if !on { return Vec::new(); }
    ranges.iter().filter_map(|r| r.shortcut).collect()
}

fn blocked_mask(ranges: &[range_names::NamedRange], keys: &[Key]) -> u32 {
    ranges.iter()
        .filter(|r| (0..32).contains(&r.number) && keys.iter().any(|k| !k.held && Some(k.shortcut) == r.shortcut))
        .fold(0, |mask, r| mask | 1 << r.number)
}

/// The Range Settings showed as `label` is no longer number `number`.
fn stale(layout: &crate::model::Layout, count: i32, number: i32, label: &str) -> bool {
    !(0..count).contains(&number) || layout.range_label(number) != label
}

pub(super) fn name_error(e: NameError) -> &'static str {
    match e {
        NameError::Taken => crate::lang::tr("Another Range already has that name."),
        NameError::TooLong => crate::lang::tr("Use 32 characters or fewer."),
    }
}

impl App {
    /// Hold exactly the shortcuts of the named Ranges and of Privacy mode. Also run by the settings timer, which retries the ones
    /// another program held.
    pub(super) fn sync_range_keys(&mut self) {
        let wanted = wanted(&self.layout.ranges, self.settings.swipe_enabled && !self.settings.disabled);
        let window = self.message_window;
        let privacy = Some(self.settings.hotkeys_combo_privacy).filter(|k| *k != 0 && !self.settings.disabled);
        if self.pages.privacy_key.map(|k| k.shortcut) != privacy {
            unregister(window, super::HOTKEY_PRIVACY);
            self.pages.privacy_key = privacy.map(|shortcut| Key { shortcut, held: false });
        }
        if let Some(key) = self.pages.privacy_key.as_mut().filter(|k| !k.held) {
            key.held = crate::privacy::shortcut(key.shortcut).is_some_and(|c| register(window, super::HOTKEY_PRIVACY, c));
        }
        if !self.pages.keys.iter().map(|k| k.shortcut).eq(wanted.iter().copied()) {
            for i in 0..self.pages.keys.len() { unregister(window, FIRST_ID + i as i32); }
            self.pages.keys = wanted.into_iter().map(|shortcut| Key { shortcut, held: false }).collect();
        }
        for (i, key) in self.pages.keys.iter_mut().enumerate().filter(|(_, k)| !k.held) {
            key.held = range_names::combo(key.shortcut).is_some_and(|c| register(window, FIRST_ID + i as i32, c));
        }
        let mask = blocked_mask(&self.layout.ranges, &self.pages.keys);
        if BLOCKED.swap(mask, Ordering::Relaxed) != mask { log(&format!("range shortcuts: blocked mask {mask:#x}")); }
    }

    /// `WM_HOTKEY`; false when the id is not a Range shortcut. The Range is looked up by the shortcut, since
    /// its number can have changed.
    pub(super) fn range_key(&mut self, id: i32) -> bool {
        if id < FIRST_ID { return false; }
        let Some(key) = self.pages.keys.get((id - FIRST_ID) as usize).copied() else { return true };
        let busy = !matches!(self.drag, Drag::None) || self.ole_drag.is_some() || self.naming.is_some() || self.renaming.is_some();
        if busy { return true; }
        if let Some(number) = self.layout.ranges.iter().find(|r| r.shortcut == Some(key.shortcut)).map(|r| r.number) {
            self.page_to(number);
        }
        true
    }

    /// An edit from Settings > Ranges. `label` is what the user saw there: a Range that was renumbered or
    /// renamed meanwhile is refused.
    pub(super) fn apply_range_edit(&mut self, number: i32, label: &str, edit: RangeEdit) -> Result<(), String> {
        if !self.settings.swipe_enabled || self.settings.disabled { return Err(crate::lang::tr("Turn on Corral and Ranges first.").into()); }
        if self.layout.desktop_locked { return Err(crate::lang::tr("The desktop is locked. Unlock it to change your Ranges.").into()); }
        if super::range_menu::naming() { return Err(crate::lang::tr("Close the Range name window on the desktop first.").into()); }
        self.page_finish_motion();
        if let RangeEdit::New(name) = edit {
            let count = self.pages_count();
            if count >= crate::pages::MAX_RANGES { return Err(crate::lang::tr("There are 8 Ranges already.").into()); }
            let mut ranges = self.layout.ranges.clone();
            if range_names::set_name(&mut ranges, count, &name).map_err(|e| name_error(e).to_string())? {
                self.commit_ranges(crate::lang::tr("New Range"), ranges);
            }
            return Ok(());
        }
        if stale(&self.layout, self.pages_count(), number, label) {
            return Err(crate::lang::tr("Your Ranges changed in the meantime. Please try again.").into());
        }
        if edit == RangeEdit::Delete {
            if !matches!(self.drag, Drag::None) { return Err(crate::lang::tr("Finish the drag on the desktop first.").into()); }
            return self.delete_range(number);
        }
        let mut ranges = self.layout.ranges.clone();
        let changed = match edit {
            RangeEdit::New(_) | RangeEdit::Delete => false, // done above
            RangeEdit::App { exe, on } => range_names::set_app(&mut ranges, number, &exe, on).map_err(|e| match e {
                AppError::NoName => crate::lang::tr("Name this Range first.").to_string(),
                AppError::Invalid => crate::lang::tr("That program cannot switch Ranges.").to_string(),
                AppError::Full => crate::trf!("A Range can have {} apps.", range_names::MAX_APPS),
                AppError::Taken(by) => crate::trf!("{} already switches to {}.", range_names::app_label(&exe), by),
            })?,
            RangeEdit::Name(name) => range_names::set_name(&mut ranges, number, &name).map_err(|e| name_error(e).to_string())?,
            RangeEdit::Shortcut(shortcut) => {
                let glance = Config::from_stored(self.settings.hotkeys_glance_enabled, self.settings.hotkeys_combo_glance_toggle, self.settings.hotkeys_combo_glance_hold);
                let changed = range_names::set_shortcut(&mut ranges, number, shortcut, &glance).map_err(|e| match e {
                    ShortcutError::NoName => crate::lang::tr("Name this Range first.").to_string(),
                    ShortcutError::Invalid => crate::lang::tr("That shortcut cannot be used.").to_string(),
                    ShortcutError::Taken(by) => crate::trf!("{} already uses that shortcut.", by),
                })?;
                // a combination this Corral holds already was refused above
                if let (true, Some(combo)) = (changed, shortcut.and_then(range_names::combo)) {
                    if !register(self.message_window, PROBE_ID, combo) {
                        return Err(crate::trf!("Another program already uses {}.", range_names::shortcut_label(combo)));
                    }
                    unregister(self.message_window, PROBE_ID);
                }
                changed
            }
        };
        if changed { self.commit_ranges(crate::lang::tr("Edit Range"), ranges); }
        Ok(())
    }

    /// Store edited Range names and shortcuts as one undo step.
    pub(super) fn commit_ranges(&mut self, step: &'static str, ranges: Vec<range_names::NamedRange>) {
        self.push_undo_before(step);
        self.layout.ranges = ranges;
        log(&format!("ranges: {step}: {:?}", self.layout.ranges));
        self.sync_range_keys();
        self.record_desk_edit();
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::range_names::NamedRange;

    fn range(number: i32, shortcut: Option<u32>) -> NamedRange {
        NamedRange { number, name: format!("R{number}"), shortcut, ..Default::default() }
    }

    #[test]
    fn shortcuts_are_released_while_ranges_or_corral_is_off() {
        let ranges = [range(0, None), range(2, Some(7)), range(3, Some(8))];
        assert_eq!(wanted(&ranges, true), [7, 8]);
        assert!(wanted(&ranges, false).is_empty());
    }

    #[test]
    fn an_edit_of_a_renumbered_or_renamed_range_is_stale() {
        let mut layout = crate::model::Layout::new();
        layout.ranges = vec![range(2, None)];
        assert!(!stale(&layout, 3, 2, "R2") && !stale(&layout, 3, 1, "Range 2"));
        range_names::renumber(&mut layout.ranges, &[0]);
        assert!(stale(&layout, 2, 2, "R2"), "gone");
        assert!(stale(&layout, 2, 1, "Range 2"), "another Range has that number now");
        assert!(!stale(&layout, 2, 1, "R2"));
        assert!(stale(&layout, 2, -1, "Range 0"));
    }

    #[test]
    fn a_range_edit_survives_the_settings_file() {
        use crate::desk_setup::Action;
        for edit in [RangeEdit::New("Work".into()), RangeEdit::Name("Gaming".into()), RangeEdit::Shortcut(Some(7)), RangeEdit::Shortcut(None), RangeEdit::App { exe: "game.exe".into(), on: true }, RangeEdit::Delete] {
            let action = Action::EditRange { number: 1, label: "Range 2".into(), edit };
            assert_eq!(serde_json::from_str::<Action>(&serde_json::to_string(&action).unwrap()).unwrap(), action);
        }
    }

    #[test]
    fn the_blocked_mask_names_ranges_by_their_present_number() {
        let keys = [Key { shortcut: 7, held: true }, Key { shortcut: 8, held: false }];
        assert_eq!(blocked_mask(&[range(2, Some(7)), range(3, Some(8))], &keys), 1 << 3);
        assert_eq!(blocked_mask(&[range(1, Some(7)), range(2, Some(8))], &keys), 1 << 2);
        assert_eq!(blocked_mask(&[range(1, None)], &keys), 0);
    }
}
