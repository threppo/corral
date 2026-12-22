//! Settings > Ranges: the list of Ranges (named-ranges-spec 3). The layout is only read here; edits go to the
//! running Corral as a request.

use crate::model::Layout;
use crate::range_names::{self, NamedRange};
use std::cell::RefCell;
use std::path::Path;

/// Row titles. A row stands for a place in the order; its name and shortcut are the description.
pub const TITLES: [&str; crate::pages::MAX_RANGES as usize] =
    ["Range 1", "Range 2", "Range 3", "Range 4", "Range 5", "Range 6", "Range 7", "Range 8"];
pub const EDIT: &str = "Edit…";
/// The row under the list.
pub const NEW: &str = "New Range";
pub const ADD: &str = "Add…";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    count: usize,
    pub ranges: Vec<NamedRange>,
    /// Bit = number of a Range whose shortcut another program holds.
    blocked: u32,
}

thread_local! {
    static LIST: RefCell<List> = const { RefCell::new(List { count: 1, ranges: Vec::new(), blocked: 0 }) };
}

fn read(layout: &Layout, blocked: u32) -> List {
    List { count: (layout.range_count().max(1) as usize).min(TITLES.len()), ranges: layout.ranges.clone(), blocked }
}

/// Read the list again. True when it changed.
pub fn refresh(path: &Path) -> bool {
    let Ok(layout) = crate::model::load_with_backup(path) else { return false };
    let blocked = if layout.ranges.iter().any(|r| r.shortcut.is_some()) {
        crate::settings::style_request::query_range_shortcuts(path).unwrap_or(0)
    } else {
        0
    };
    let new = read(&layout, blocked);
    LIST.with(|l| std::mem::replace(&mut *l.borrow_mut(), new.clone()) != new)
}

pub fn list() -> List {
    LIST.with(|l| l.borrow().clone())
}

pub fn exists(number: u8) -> bool {
    LIST.with(|l| usize::from(number) < l.borrow().count)
}

pub fn count() -> usize {
    LIST.with(|l| l.borrow().count)
}

/// The Range a row title stands for.
pub fn number_of(title: &str) -> Option<i32> {
    TITLES.iter().position(|t| *t == title).map(|n| n as i32)
}

pub fn description(number: i32) -> String {
    LIST.with(|l| describe(&l.borrow(), number))
}

fn describe(list: &List, number: i32) -> String {
    let Some(range) = list.ranges.iter().find(|r| r.number == number) else { return "No name yet".into() };
    let shortcut = match range.shortcut.and_then(range_names::combo).map(range_names::shortcut_label) {
        Some(s) if list.blocked & 1u32.checked_shl(number as u32).unwrap_or(0) != 0 => format!("{s} is used by another program"),
        Some(s) => s,
        None => "No shortcut".into(),
    };
    format!("{} · {shortcut}", range.name)
}

/// One line of the shortcut menu: label, stored value (0 = none), checked, enabled.
pub type Choice = (String, u32, bool, bool);

/// Shortcuts offered for Range `number`. The ones of other Ranges are listed but cannot be picked; a stored one
/// that is not on the list stays visible.
pub fn choices(ranges: &[NamedRange], number: i32) -> Vec<Choice> {
    let current = ranges.iter().find(|r| r.number == number).and_then(|r| r.shortcut);
    let mut out = vec![("No shortcut".to_string(), 0, current.is_none(), true)];
    let extra = current.filter(|c| !range_names::SHORTCUTS.contains(c));
    for value in extra.into_iter().chain(range_names::SHORTCUTS) {
        let Some(label) = range_names::combo(value).map(range_names::shortcut_label) else { continue };
        let other = ranges.iter().find(|r| r.number != number && r.shortcut == Some(value));
        let label = other.map_or(label.clone(), |r| format!("{label} ({})", r.name));
        out.push((label, value, current == Some(value), other.is_none()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::range_names::SHORTCUTS;

    fn named(number: i32, name: &str, shortcut: Option<u32>) -> NamedRange {
        NamedRange { number, name: name.into(), shortcut, ..Default::default() }
    }

    #[test]
    fn rows_say_name_shortcut_and_when_another_program_has_it() {
        let list = List { count: 3, ranges: vec![named(1, "Gaming", Some(SHORTCUTS[1])), named(2, "Work", None)], blocked: 0 };
        assert_eq!(describe(&list, 0), "No name yet");
        assert_eq!(describe(&list, 1), "Gaming · Ctrl + Alt + 2");
        assert_eq!(describe(&list, 2), "Work · No shortcut");
        assert_eq!(describe(&List { blocked: 1 << 1, ..list }, 1), "Gaming · Ctrl + Alt + 2 is used by another program");
    }

    #[test]
    fn the_list_follows_the_layout_and_stops_at_eight() {
        let mut layout = Layout::new();
        assert_eq!(read(&layout, 0).count, 1);
        layout.ranges = vec![named(2, "Gaming", None)];
        assert_eq!(read(&layout, 0).count, 3);
        layout.icon_pages.insert("a".into(), 30);
        assert_eq!(read(&layout, 0).count, 8);
        assert_eq!((number_of("Range 1"), number_of("Range 8"), number_of("Range 9")), (Some(0), Some(7), None));
    }

    #[test]
    fn shortcuts_of_other_ranges_are_shown_but_not_offered() {
        let custom = 0x5_0041; // Win + Ctrl + A, only from a hand-edited file
        let ranges = [named(0, "Work", Some(SHORTCUTS[0])), named(1, "Gaming", Some(custom))];
        let c = choices(&ranges, 1);
        assert_eq!(c.len(), SHORTCUTS.len() + 2);
        assert_eq!(c[0], ("No shortcut".into(), 0, false, true));
        assert_eq!(c[1], ("Win + Ctrl + A".into(), custom, true, true));
        assert_eq!(c[2], ("Ctrl + Alt + 1 (Work)".into(), SHORTCUTS[0], false, false));
        assert_eq!(c[3], ("Ctrl + Alt + 2".into(), SHORTCUTS[1], false, true));
    }
}
