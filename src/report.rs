//! "Report a problem" (install-update-spec 4): facts about this Corral that hold no name of a file, folder or person.
//! Corral's own log is never read for it, because it does hold file names.

use crate::model::{self, GroupContent};
use crate::{dialog, update};
use std::path::Path;
use windows::Win32::Foundation::HWND;

/// The row on Settings > About.
pub const ROW: &str = "Report a problem";

/// Rust's own messages that hold only numbers. Any other text could be a file name, so it is left out.
const SAFE: &[&str] = &[
    "called `Option::unwrap()` on a `None` value",
    "index out of bounds: the len is ",
    "attempt to ",
    "range end index ",
    "range start index ",
    "slice index starts at ",
    "already borrowed: BorrowMutError",
    "already mutably borrowed: BorrowError",
    "RefCell already borrowed",
    "RefCell already mutably borrowed",
];

/// Where the last crash in an error log was: "src/app/mod.rs:10:5, index out of bounds: ...".
fn last_crash(log: &str) -> Option<String> {
    let (_, after) = log.rsplit_once(" panicked at ")?;
    let mut lines = after.lines();
    let place = lines.next()?.trim_end_matches(':').replace('\\', "/");
    // a path before "src" is the builder's
    let place = place.rfind("src/").map(|at| place[at..].to_string()).filter(|p| p.is_ascii()).unwrap_or_else(|| "unknown place".into());
    let message = lines.next().unwrap_or_default().trim();
    Some(if SAFE.iter().any(|safe| message.starts_with(safe)) { format!("{place}, {message}") } else { place })
}

fn counted(layout: Option<&model::Layout>) -> String {
    let Some(layout) = layout else { return "layout: could not be read".into() };
    let count = |kind: fn(&GroupContent) -> bool| layout.groups.iter().filter(|g| kind(&g.content)).count();
    format!("Corrals {}, Folder Gates {}, Notes {}",
        count(|c| matches!(c, GroupContent::Items { .. })), count(|c| matches!(c, GroupContent::Portal { .. })), count(|c| matches!(c, GroupContent::Notes { .. })))
}

fn facts(layout: &Path) -> Vec<String> {
    let build = crate::settings_ui::windows_build();
    let displays: Vec<_> = crate::desktop::monitors().iter()
        .map(|m| format!("{} x {} at {} %", m.bounds.width(), m.bounds.height(), m.dpi * 100 / 96)).collect();
    let mut facts = vec![
        if crate::home::is_portable() { concat!("Corral ", env!("CARGO_PKG_VERSION"), ", portable") } else { concat!("Corral ", env!("CARGO_PKG_VERSION")) }.to_string(),
        format!("Windows {}, build {build}", if build >= 22000 { 11 } else { 10 }),
        format!("Displays: {}", displays.join(", ")),
        counted(model::load_with_backup(layout).ok().as_ref()),
    ];
    if let Some(dir) = crate::autostart::log_folder() {
        for (name, when) in [("stderr.log", "this run"), ("previous-stderr.log", "the run before")] {
            if let Some(crash) = std::fs::read_to_string(dir.join(name)).ok().and_then(|text| last_crash(&text)) {
                facts.push(format!("Crash in {when}: {crash}"));
                break;
            }
        }
    }
    facts
}

fn listed(facts: &[String]) -> String {
    facts.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n")
}

/// For somebody without a GitHub account, to send in a message.
fn message(facts: &[String]) -> String {
    format!("{}\r\n\r\n\r\n{}\r\n", crate::lang::tr("What happened:"), listed(facts).replace('\n', "\r\n"))
}

fn address(facts: &[String]) -> String {
    let body = format!("**What happened**\n\n\n**What did you expect?**\n\n\n**Details**\n{}\n", listed(facts));
    let mut url = format!("{}/issues/new?body=", update::PROJECT);
    for byte in body.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) { url.push(byte as char) } else { url.push_str(&format!("%{byte:02X}")) }
    }
    url
}

fn question(facts: &[String]) -> dialog::DialogSpec {
    let mut spec = dialog::DialogSpec::new(
        crate::lang::tr(ROW),
        crate::lang::tr("The report holds only the lines below. Post it on GitHub, or copy it into a message, and add what happened."),
        crate::lang::tr("Open GitHub"),
    );
    spec.left_action = Some(crate::lang::tr("Copy text").into());
    spec.rows = facts.iter().map(|f| dialog::DialogRow::new(dialog::RowKind::Item, f.clone())).collect();
    spec
}

pub fn run(owner: HWND, light: bool, layout: &Path) {
    let facts = facts(layout);
    match dialog::show(owner, light, question(&facts)).action {
        dialog::Action::Primary => crate::removal::browse(owner, &address(&facts)),
        dialog::Action::Left => {
            crate::app::copy_text_to_clipboard(&message(&facts));
            dialog::notice(owner, light, crate::lang::tr("Copied"), crate::lang::tr("Paste it into a message and add what happened."));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crash_gives_its_place_and_never_a_name() {
        let log = "old line\nthread 'main' (4242) panicked at src\\app\\mod.rs:10:5:\nindex out of bounds: the len is 3 but the index is 7\nnote: run\n";
        assert_eq!(last_crash(log).as_deref(), Some("src/app/mod.rs:10:5, index out of bounds: the len is 3 but the index is 7"));
        let named = "thread 'main' panicked at C:\\Users\\Somebody\\code\\src\\shell.rs:1:2:\ncannot open C:\\Users\\Somebody\\Desktop\\secret.txt\n";
        assert_eq!(last_crash(named).as_deref(), Some("src/shell.rs:1:2"));
        let wrapped = "thread 'main' panicked at src/a.rs:1:2:\ncalled `Result::unwrap()` on an `Err` value: \"secret.txt\"\n";
        assert_eq!(last_crash(wrapped).as_deref(), Some("src/a.rs:1:2"));
        assert_eq!(last_crash("thread 'main' panicked at C:\\Users\\Somebody\\x.rs:1:2:\n").as_deref(), Some("unknown place"));
        let two = format!("{named}{log}");
        assert!(last_crash(&two).unwrap().starts_with("src/app/mod.rs"), "the last one");
        assert_eq!(last_crash("nothing wrong here"), None);
    }

    #[test]
    fn the_address_is_plain_ascii_and_short_enough_for_windows() {
        let mut facts = facts(Path::new(r"C:\no such\layout.json"));
        facts.push(format!("Crash in the run before: {}", "x".repeat(200)));
        let url = address(&facts);
        assert!(url.starts_with("https://github.com/threppo/corral/issues/new?body=%2A%2AWhat%20happened"));
        assert!(url.bytes().all(|b| b.is_ascii_graphic()) && !url.contains('"') && !url.contains('&'));
        assert!(url.len() < 2000, "{}", url.len());
    }

    #[test]
    fn the_report_shows_everything_it_sends_and_no_folder() {
        let facts = facts(Path::new(r"C:\no such\layout.json"));
        assert_eq!(question(&facts).rows.iter().map(|r| r.text.clone()).collect::<Vec<_>>(), facts);
        let user = std::env::var("USERNAME").unwrap().to_lowercase();
        assert!(facts.iter().all(|f| !f.contains(":\\") && !f.to_lowercase().contains(&user)), "{facts:?}");
    }
}
