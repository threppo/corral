//! "Open all" of a Corral or Gate: opens everything it shows, after a question that names the items.

use super::{APP, App, log};
use crate::dialog::{self, Action, DialogRow, DialogSpec, RowKind};
use crate::shell;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{AppendMenuW, HMENU, MF_GRAYED, MF_STRING, PostMessageW, WM_APP};
use windows::core::HSTRING;

/// Posted to the message window: ask, then open (wparam = the Corral).
pub(super) const WM_OPEN_ALL: u32 = WM_APP + 0x27;
/// More than this is a mistake rather than a set of things to work with.
const LIMIT: usize = 30;
/// Names the question lists.
const LISTED: usize = 8;

static ASKING: AtomicBool = AtomicBool::new(false);

/// The menu line for `count` items, and whether it can be picked. One item is a double-click.
fn menu_line(count: usize) -> Option<(String, bool)> {
    match count {
        0 | 1 => None,
        2..=LIMIT => Some((crate::trf!("Open all {} items...", count), true)),
        _ => Some((crate::trf!("Open all (up to {} items)", LIMIT), false)),
    }
}

fn question(title: &str, names: &[String]) -> DialogSpec {
    let mut spec = DialogSpec::new(crate::trf!("Open all {} items?", names.len()), crate::trf!("Everything in {} opens at once.", title), crate::lang::tr("Open all"));
    // one more name instead of "and 1 more"
    let shown = if names.len() <= LISTED + 1 { names.len() } else { LISTED };
    spec.rows = names[..shown].iter().map(|n| DialogRow::new(RowKind::Item, n.as_str())).collect();
    if shown < names.len() { spec.rows.push(DialogRow::new(RowKind::Caption, crate::trf!("and {} more", names.len() - shown))); }
    spec
}

impl App {
    /// What the Corral shows now: a filter or a running search counts.
    fn open_all_items(&self, id: u64) -> Vec<(String, String)> {
        let Some(group) = self.layout.groups.iter().find(|g| g.id == id) else { return Vec::new() };
        self.group_members(group).into_iter().map(|i| (i.shell.parsing_name.clone(), i.shell.display_name.clone())).collect()
    }

    pub(super) fn append_open_all(&self, menu: HMENU, id: u64, command: usize) {
        let Some((text, enabled)) = menu_line(self.open_all_items(id).len()) else { return };
        unsafe { let _ = AppendMenuW(menu, if enabled { MF_STRING } else { MF_STRING | MF_GRAYED }, command, &HSTRING::from(text)); }
    }

    /// Ask through a posted message, so neither the question nor a slow program holds up the desktop.
    pub(super) fn open_all(&self, id: u64) {
        unsafe { let _ = PostMessageW(self.message_window, WM_OPEN_ALL, WPARAM(id as usize), LPARAM(0)); }
    }
}

/// Runs from `window_proc`, without an `APP` borrow.
pub(super) fn dispatch(id: u64) {
    let items = || APP.with(|cell| {
        let guard = cell.try_borrow().ok()?;
        let app = guard.as_ref()?;
        let title = app.layout.groups.iter().find(|g| g.id == id)?.title.clone();
        Some((title, app.open_all_items(id), app.preview_host.unwrap_or_default()))
    });
    if ASKING.swap(true, Ordering::Relaxed) { return; }
    if let Some((title, asked, owner)) = items().filter(|(_, l, _)| menu_line(l.len()).is_some_and(|(_, on)| on)) {
        let names: Vec<String> = asked.iter().map(|(_, name)| name.clone()).collect();
        if dialog::show(owner, dialog::system_light(), question(&title, &names)).action == Action::Primary {
            // only what the question named and what is still there
            let now = items().map(|(_, l, _)| l).unwrap_or_default();
            let mut failed = Vec::new();
            for (path, name) in asked.iter().filter(|(path, _)| now.iter().any(|(p, _)| p == path)) {
                if shell::open_item(path).is_err() { failed.push(name.as_str()); }
            }
            log(&format!("open all: {} of {} item(s) opened", asked.len() - failed.len(), asked.len()));
            if !failed.is_empty() { report(owner, &failed); }
        }
    }
    ASKING.store(false, Ordering::Relaxed);
}

fn report(owner: HWND, failed: &[&str]) {
    let text = match failed {
        [one] => crate::trf!("{} could not be opened.", one),
        [one, rest @ ..] => crate::trf!("{} and {} more could not be opened.", one, rest.len()),
        [] => return,
    };
    dialog::notice(owner, dialog::system_light(), "Corral", &text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_offers_two_to_thirty_items() {
        assert_eq!((menu_line(0), menu_line(1)), (None, None));
        assert_eq!(menu_line(2), Some(("Open all 2 items...".into(), true)));
        assert!(menu_line(LIMIT).unwrap().1 && !menu_line(LIMIT + 1).unwrap().1);
    }

    #[test]
    fn the_question_names_the_items_and_counts_the_rest() {
        let names = |n: usize| (0..n).map(|i| format!("Item {i}")).collect::<Vec<_>>();
        let rows = |n: usize| question("Work", &names(n)).rows;
        assert_eq!((rows(3).len(), rows(9).len(), rows(10).len()), (3, 9, 9));
        assert_eq!(rows(9)[8].text, "Item 8");
        assert_eq!((rows(12)[8].text.as_str(), rows(12)[8].kind), ("and 4 more", RowKind::Caption));
        assert_eq!(question("Work", &names(3)).title, "Open all 3 items?");
    }
}
