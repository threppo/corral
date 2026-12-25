//! Settings > Ranges: the list of Ranges (named-ranges-spec 3). The layout is only read here; edits go to the
//! running Corral as a request.

use crate::dialog::{DialogRow, DialogSpec, RowKind};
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
    /// Range and title of every Corral that is on one Range only.
    corrals: Vec<(i32, String)>,
}

thread_local! {
    static LIST: RefCell<List> = const { RefCell::new(List { count: 1, ranges: Vec::new(), blocked: 0, corrals: Vec::new() }) };
}

fn read(layout: &Layout, blocked: u32) -> List {
    let corrals = layout.groups.iter().filter(|g| !g.all_pages).map(|g| (g.swipe_index, g.title.clone())).collect();
    List { count: (layout.range_count().max(1) as usize).min(TITLES.len()), ranges: layout.ranges.clone(), blocked, corrals }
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
    let Some(range) = list.ranges.iter().find(|r| r.number == number) else { return crate::lang::tr("No name yet").into() };
    let shortcut = match range.shortcut.and_then(range_names::combo).map(range_names::shortcut_label) {
        Some(s) if list.blocked & 1u32.checked_shl(number as u32).unwrap_or(0) != 0 => crate::trf!("{} is used by another program", s),
        Some(s) => s,
        None => crate::lang::tr("No shortcut").into(),
    };
    let apps = match range.apps.as_slice() {
        [] => String::new(),
        [one] => crate::trf!(" · shows with {}", range_names::app_label(one)),
        [one, two] => crate::trf!(" · shows with {} and {}", range_names::app_label(one), range_names::app_label(two)),
        [one, rest @ ..] => crate::trf!(" · shows with {} and {} more", range_names::app_label(one), rest.len()),
    };
    format!("{} · {shortcut}{apps}", range.name)
}

/// The question before Range `number` is deleted (named-ranges-spec 10).
pub fn delete_question(list: &List, number: i32) -> DialogSpec {
    const LISTED: usize = 8;
    let to = range_names::label(&list.ranges, if number > 0 { number - 1 } else { 1 });
    let titles: Vec<&str> = list.corrals.iter().filter(|(n, _)| *n == number).map(|(_, t)| t.as_str()).collect();
    let mut spec = DialogSpec::new(
        crate::trf!("Delete {}?", range_names::label(&list.ranges, number)),
        if titles.is_empty() {
            crate::trf!("Icons on it move to {}. No files are deleted. Ctrl+Z on the desktop brings it back.", to)
        } else {
            crate::trf!("These and any icons on it move to {}. No files are deleted. Ctrl+Z on the desktop brings it back.", to)
        },
        crate::lang::tr("Delete"),
    );
    spec.primary.danger = true;
    let shown = if titles.len() <= LISTED + 1 { titles.len() } else { LISTED };
    spec.rows = titles[..shown].iter().map(|t| DialogRow::new(RowKind::Item, *t)).collect();
    if shown < titles.len() { spec.rows.push(DialogRow::new(RowKind::Caption, crate::trf!("and {} more", titles.len() - shown))); }
    spec
}

/// One line of the app menu: label, file name, already on the list, enabled.
pub type AppChoice = (String, String, bool, bool);

/// The apps of Range `number`, then the ones that are open now. An app of another Range is shown but cannot be
/// picked.
pub fn app_choices(ranges: &[NamedRange], number: i32, open: &[crate::app_process::App]) -> Vec<AppChoice> {
    let mine = ranges.iter().find(|r| r.number == number).map_or(&[][..], |r| &r.apps);
    let text = |app: &crate::app_process::App| {
        let file = range_names::app_label(&app.exe);
        let mut name: String = app.name.chars().take(40).collect();
        if name.len() < app.name.len() { name.push('…'); }
        if name.eq_ignore_ascii_case(file) { name } else { format!("{name} ({file})") }
    };
    let named = |exe: &str| open.iter().find(|a| a.exe.eq_ignore_ascii_case(exe)).filter(|_| !exe.ends_with('\\'));
    let mut out: Vec<AppChoice> = mine.iter()
        .map(|exe| (crate::trf!("Remove {}", named(exe).map_or_else(|| range_names::app_label(exe).to_string(), text)), exe.clone(), true, true)).collect();
    for app in open {
        let range = range_names::range_of_program(ranges, &app.path).map(|(n, _)| n);
        if range == Some(number) { continue; }
        let other = range.map(|n| range_names::label(ranges, n));
        let label = other.as_ref().map_or_else(|| text(app), |range| format!("{}: {range}", text(app)));
        out.push((label, app.exe.clone(), false, other.is_none()));
    }
    out
}

/// One line of the shortcut menu: label, stored value (0 = none), checked, enabled.
pub type Choice = (String, u32, bool, bool);

/// Shortcuts offered for Range `number`. The ones of other Ranges are listed but cannot be picked; a stored one
/// that is not on the list stays visible.
pub fn choices(ranges: &[NamedRange], number: i32) -> Vec<Choice> {
    let current = ranges.iter().find(|r| r.number == number).and_then(|r| r.shortcut);
    let mut out = vec![(crate::lang::tr("No shortcut").to_string(), 0, current.is_none(), true)];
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
        let list = List { count: 3, ranges: vec![named(1, "Gaming", Some(SHORTCUTS[1])), named(2, "Work", None)], blocked: 0, corrals: vec![] };
        assert_eq!(describe(&list, 0), "No name yet");
        assert_eq!(describe(&list, 1), "Gaming · Ctrl + Alt + 2");
        assert_eq!(describe(&list, 2), "Work · No shortcut");
        assert_eq!(describe(&List { blocked: 1 << 1, ..list }, 1), "Gaming · Ctrl + Alt + 2 is used by another program");
    }

    #[test]
    fn rows_name_the_apps_and_the_menu_lists_own_open_and_taken_ones() {
        let mut ranges = vec![named(0, "Work", None), named(1, "Gaming", None)];
        range_names::set_app(&mut ranges, 0, "winword.exe", true).unwrap();
        let mut says = vec![];
        for exe in ["doom.exe", "witcher3.exe", "portal.exe"] {
            range_names::set_app(&mut ranges, 1, exe, true).unwrap();
            says.push(describe(&List { count: 2, ranges: ranges.clone(), blocked: 0, corrals: vec![] }, 1));
        }
        assert_eq!(says, ["Gaming · No shortcut · shows with doom", "Gaming · No shortcut · shows with doom and witcher3",
            "Gaming · No shortcut · shows with doom and 2 more"]);
        let app = |exe: &str, name: &str| crate::app_process::App { exe: exe.into(), name: name.into(), path: format!("C:\\a\\{exe}") };
        let open = [app("Doom.exe", "DOOM Eternal"), app("notepad.exe", "Notepad"), app("WINWORD.EXE", "Microsoft Word")];
        let c = app_choices(&ranges, 1, &open);
        let line = |i: usize| (c[i].0.as_str(), c[i].2, c[i].3);
        assert_eq!(line(0), ("Remove DOOM Eternal (Doom)", true, true));
        assert_eq!((line(1), line(2)), (("Remove witcher3", true, true), ("Remove portal", true, true)));
        assert_eq!(line(3), ("Notepad", false, true));
        assert_eq!(line(4), ("Microsoft Word (WINWORD): Work", false, false));
    }

    #[test]
    fn the_delete_question_says_what_moves_where() {
        let corrals = |n: usize| (0..n).map(|i| (1, format!("C{i}"))).chain([(0, "Other".into())]).collect();
        let list = |n| List { count: 3, ranges: vec![named(0, "Work", None), named(1, "Gaming", None)], blocked: 0, corrals: corrals(n) };
        let q = delete_question(&list(1), 1);
        assert_eq!((q.title.as_str(), q.primary.danger), ("Delete Gaming?", true));
        assert!(q.body.starts_with("These and any icons on it move to Work."));
        assert_eq!(q.rows, [DialogRow::new(RowKind::Item, "C0")]);
        assert_eq!(delete_question(&list(12), 1).rows.last().unwrap().text, "and 4 more");
        let q = delete_question(&list(0), 2);
        assert!(q.rows.is_empty() && q.title == "Delete Range 3?" && q.body.starts_with("Icons on it move to Gaming."));
        assert!(delete_question(&list(0), 0).body.contains("move to Gaming."), "the first goes to the next one");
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
