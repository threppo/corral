//! Names and shortcuts of Ranges (named-ranges-spec 2, 4). Only named Ranges have an entry; the entries live in the layout, so
//! undo and backups carry them together with the Range numbers they belong to.

use crate::peek_keys::{self, Combo, MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_WIN, Stored};
use serde::{Deserialize, Deserializer, Serialize};

pub const MAX_NAME_CHARS: usize = 32;
/// Entries above this number are treated as broken: Range lists are sized by the highest number in use.
const MAX_NUMBER: i32 = 63;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedRange {
    pub number: i32,
    pub name: String,
    /// Stored like the Glance shortcuts: modifiers << 16 | key.
    #[serde(default, deserialize_with = "lenient_shortcut", skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<u32>,
    /// File names of the programs that switch to this Range when they start.
    #[serde(default, deserialize_with = "lenient_apps", skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<String>,
    /// Keys of a later build are carried through a load and save.
    #[serde(flatten)]
    pub extra: std::collections::BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    TooLong,
    Taken,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShortcutError {
    /// Only a named Range can have a shortcut.
    NoName,
    Invalid,
    /// What uses it already.
    Taken(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppError {
    /// Only a named Range can have apps.
    NoName,
    /// Not a program, or one that never closes (Windows' own desktop, Corral).
    Invalid,
    Full,
    /// Name of the Range it switches to already.
    Taken(String),
}

pub const MAX_APPS: usize = 64;

const CTRL_ALT: u32 = ((MOD_CTRL | MOD_ALT) as u32) << 16;
const SHIFT: u32 = (MOD_SHIFT as u32) << 16;
/// Offered in Settings: Ctrl + Alt + 1 to 8, then the same with Shift. No letters: Ctrl + Alt is AltGr, which
/// types letters on many keyboards.
pub const SHORTCUTS: [u32; 16] = {
    let mut all = [0; 16];
    let mut i = 0;
    while i < 8 {
        all[i] = CTRL_ALT | (0x31 + i as u32);
        all[i + 8] = CTRL_ALT | SHIFT | (0x31 + i as u32);
        i += 1;
    }
    all
};
const FIND: Combo = Combo { mods: MOD_CTRL | MOD_ALT, key: 'F' as u32 };
const QUIT: Combo = Combo { mods: MOD_CTRL | MOD_ALT | MOD_SHIFT, key: 'Q' as u32 };

/// The key combination of a stored shortcut, if it is one Corral accepts.
pub fn combo(stored: u32) -> Option<Combo> {
    match peek_keys::decode_stored(stored) {
        Stored::Combo(c) => Some(c),
        _ => None,
    }
}

/// "Ctrl + Alt + 1"
pub fn shortcut_label(c: Combo) -> String {
    let mut parts: Vec<String> = [(MOD_WIN, "Win"), (MOD_CTRL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_SHIFT, "Shift")]
        .iter().filter(|(bit, _)| c.mods & bit != 0).map(|(_, name)| name.to_string()).collect();
    parts.push(match c.key {
        0x20 => crate::lang::tr("Space").into(),
        0x70..=0x7B => format!("F{}", c.key - 0x6F),
        0x30..=0x39 | 0x41..=0x5A => char::from(c.key as u8).to_string(),
        _ => crate::lang::tr("Tilde").into(),
    });
    parts.join(" + ")
}

/// Corral's own fixed shortcut on `c`.
fn reserved(c: Combo) -> Option<&'static str> {
    if c == FIND { Some(crate::lang::tr("Find anything")) } else if c == QUIT { Some(crate::lang::tr("Quit Corral")) } else { None }
}

/// Give the named Range `number` a shortcut, or take it away. `Ok(false)` = nothing changed.
pub fn set_shortcut(ranges: &mut [NamedRange], number: i32, shortcut: Option<u32>, glance: &peek_keys::Config) -> Result<bool, ShortcutError> {
    let Some(at) = ranges.iter().position(|r| r.number == number) else { return Err(ShortcutError::NoName) };
    if ranges[at].shortcut == shortcut { return Ok(false); }
    if let Some(stored) = shortcut {
        let c = combo(stored).ok_or(ShortcutError::Invalid)?;
        let taken = reserved(c).map(str::to_string)
            .or_else(|| (glance.enabled && (glance.toggle == Some(c) || glance.hold == Some(c))).then(|| crate::lang::tr("Glance").into()))
            .or_else(|| ranges.iter().find(|r| r.number != number && r.shortcut == Some(stored)).map(|r| r.name.clone()));
        if let Some(by) = taken { return Err(ShortcutError::Taken(by)); }
    }
    ranges[at].shortcut = shortcut;
    Ok(true)
}

/// A shortcut Corral does not accept is dropped; the Range keeps its name.
fn lenient_shortcut<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(value.as_u64().and_then(|v| u32::try_from(v).ok()).filter(|v| combo(*v).is_some_and(|c| reserved(c).is_none())))
}

/// The file name of a program from a path or a name, if it can switch Ranges.
pub fn app_name(path: &str) -> Option<String> {
    let name = path.rsplit(['\\', '/']).next().unwrap_or("").trim();
    let lower = name.to_lowercase();
    let stem = lower.strip_suffix(".exe")?;
    let usable = !stem.is_empty() && name.chars().count() <= 128 && !name.chars().any(char::is_control)
        && !matches!(stem, "explorer" | "applicationframehost" | "corral");
    usable.then(|| name.to_string())
}

/// A folder whose programs all count as one app (a game): an absolute path with a `\` at its end. A drive and the
/// folders everything is installed in are refused.
pub fn app_folder(path: &str) -> Option<String> {
    let mut parts = path.strip_suffix('\\')?.split('\\');
    let drive = parts.next()?;
    let rest: Vec<&str> = parts.collect();
    let usable = drive.len() == 2 && drive.ends_with(':') && drive.as_bytes()[0].is_ascii_alphabetic()
        && path.chars().count() <= 512 && !path.contains(|c: char| c.is_control() || "/\"<>|?*".contains(c))
        && rest.iter().all(|p| !matches!(*p, "" | "." | ".."))
        && match rest.as_slice() {
            [] => false,
            [one] => !["windows", "users", "program files", "program files (x86)", "programdata"].contains(&one.to_lowercase().as_str()),
            _ => true,
        };
    usable.then(|| path.to_string())
}

/// An entry of a Range's app list: a program's file name, or a folder (see [`app_folder`]).
fn app_entry(text: &str) -> Option<String> {
    if text.ends_with('\\') { app_folder(text) } else { app_name(text) }
}

/// "witcher3" for "witcher3.exe", "Doom" for "C:\Games\Doom\"
pub fn app_label(exe: &str) -> &str {
    if let Some(folder) = exe.strip_suffix('\\') { return folder.rsplit('\\').next().unwrap_or(folder); }
    let at = exe.len().saturating_sub(4);
    if exe.get(at..).is_some_and(|e| e.eq_ignore_ascii_case(".exe")) { &exe[..at] } else { exe }
}

/// The Range `exe` switches to.
pub fn range_of_app(ranges: &[NamedRange], exe: &str) -> Option<i32> {
    ranges.iter().find(|r| r.apps.iter().any(|a| same(a, exe))).map(|r| r.number)
}

/// The Range that shows for the program at `path`, and the entry that says so. A program's own name goes before a
/// folder, and a folder before the ones around it.
pub fn range_of_program<'a>(ranges: &'a [NamedRange], path: &str) -> Option<(i32, &'a str)> {
    let name = path.rsplit('\\').next().unwrap_or(path);
    let lower = path.to_lowercase();
    ranges.iter().flat_map(|r| r.apps.iter().map(|a| (r.number, a.as_str())))
        .filter(|(_, a)| if a.ends_with('\\') { lower.starts_with(&a.to_lowercase()) } else { same(a, name) })
        .max_by_key(|(_, a)| if a.ends_with('\\') { a.len() } else { usize::MAX })
}

/// `entry` and the entries it stands for: `inside` tells whether a program of that name is in the folder `entry`.
fn covers(entry: &str, inside: &dyn Fn(&str) -> bool, other: &str) -> bool {
    same(entry, other) || entry.ends_with('\\') && !other.ends_with('\\') && inside(other)
}

/// The Range that shows when the item behind `entry` opens.
pub fn linked(ranges: &[NamedRange], entry: &str, inside: &dyn Fn(&str) -> bool) -> Option<i32> {
    ranges.iter().find(|r| r.apps.iter().any(|a| covers(entry, inside, a))).map(|r| r.number)
}

/// Let only the named Range `to` show when `entry` opens; `None` = no Range. `Ok(false)` = nothing changed.
pub fn link(ranges: &mut [NamedRange], entry: &str, inside: &dyn Fn(&str) -> bool, to: Option<i32>) -> Result<bool, AppError> {
    if linked(ranges, entry, inside) == to { return Ok(false); }
    let entry = app_entry(entry).ok_or(AppError::Invalid)?;
    let target = match to {
        None => None,
        Some(n) => Some(ranges.iter().position(|r| r.number == n).ok_or(AppError::NoName)?),
    };
    if target.is_some_and(|at| ranges[at].apps.len() >= MAX_APPS) { return Err(AppError::Full); }
    for r in ranges.iter_mut() { r.apps.retain(|a| !covers(&entry, inside, a)); }
    if let Some(at) = target { ranges[at].apps.push(entry); }
    Ok(true)
}

/// Add an app to the named Range `number`, or take it away. `Ok(false)` = nothing changed.
pub fn set_app(ranges: &mut [NamedRange], number: i32, exe: &str, on: bool) -> Result<bool, AppError> {
    let Some(at) = ranges.iter().position(|r| r.number == number) else { return Err(AppError::NoName) };
    let has = ranges[at].apps.iter().position(|a| same(a, exe));
    match (has, on) {
        (Some(i), false) => { ranges[at].apps.remove(i); Ok(true) }
        (Some(_), true) | (None, false) => Ok(false),
        (None, true) => {
            let exe = app_entry(exe).ok_or(AppError::Invalid)?;
            if let Some(other) = range_of_app(ranges, &exe) { return Err(AppError::Taken(label(ranges, other))); }
            if ranges[at].apps.len() >= MAX_APPS { return Err(AppError::Full); }
            ranges[at].apps.push(exe);
            Ok(true)
        }
    }
}

/// Entries that are not usable programs are dropped; the Range keeps its name.
fn lenient_apps<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let mut apps: Vec<String> = Vec::new();
    for app in value.as_array().into_iter().flatten().filter_map(|v| v.as_str()).filter_map(app_entry) {
        if apps.len() < MAX_APPS && !apps.iter().any(|a| same(a, &app)) { apps.push(app); }
    }
    Ok(apps)
}

/// The name as it is stored: one line, no surrounding or repeated spaces. Empty = no name.
pub fn clean(name: &str) -> String {
    name.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub fn name_of(ranges: &[NamedRange], number: i32) -> Option<&str> {
    ranges.iter().find(|r| r.number == number).map(|r| r.name.as_str())
}

/// What the user reads: the name, or "Range 2" for the Range with number 1.
pub fn label(ranges: &[NamedRange], number: i32) -> String {
    name_of(ranges, number).map_or_else(|| crate::trf!("Range {}", number.saturating_add(1)), str::to_string)
}

/// The Range whose label without a name would read `name`.
fn generic(name: &str) -> Option<i32> {
    (0..=MAX_NUMBER).find(|n| same(&crate::trf!("Range {}", n + 1), name))
}

/// Name Range `number`, or remove its name when `name` is empty or the Range's own generic label (which would
/// be wrong as soon as another Range is deleted). Other generic labels are taken: a Range called "Range 3"
/// could stand next to the real third one. `Ok(false)` = nothing changed.
pub fn set_name(ranges: &mut Vec<NamedRange>, number: i32, name: &str) -> Result<bool, NameError> {
    let mut name = clean(name);
    if name.chars().count() > MAX_NAME_CHARS { return Err(NameError::TooLong); }
    match generic(&name) {
        Some(n) if n == number => name.clear(),
        Some(_) => return Err(NameError::Taken),
        None => {}
    }
    if ranges.iter().any(|r| r.number != number && same(&r.name, &name)) { return Err(NameError::Taken); }
    if name_of(ranges, number).unwrap_or_default() == name { return Ok(false); }
    if name.is_empty() {
        ranges.retain(|r| r.number != number);
    } else if let Some(range) = ranges.iter_mut().find(|r| r.number == number) {
        range.name = name;
    } else {
        ranges.push(NamedRange { number, name, ..Default::default() });
        ranges.sort_by_key(|r| r.number);
    }
    Ok(true)
}

/// The Ranges in `removed` were deleted: the entries follow their Ranges, like Corrals and loose icons do.
pub fn renumber(ranges: &mut Vec<NamedRange>, removed: &[i32]) {
    ranges.retain(|r| !removed.contains(&r.number));
    for r in ranges { r.number = crate::pages::renumber(r.number, removed); }
}

/// Broken entries are skipped and never stop a layout from loading; of two entries with one number or
/// name the first wins, and likewise of two equal shortcuts.
pub fn lenient<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<NamedRange>, D::Error> {
    let mut out: Vec<NamedRange> = Vec::new();
    if let serde_json::Value::Array(entries) = serde_json::Value::deserialize(d)? {
        for entry in entries {
            let Ok(mut range) = serde_json::from_value::<NamedRange>(entry) else { continue };
            range.name = clean(&range.name);
            let valid = (0..=MAX_NUMBER).contains(&range.number)
                && !range.name.is_empty()
                && range.name.chars().count() <= MAX_NAME_CHARS
                && !out.iter().any(|r| r.number == range.number || same(&r.name, &range.name));
            if !valid { continue; }
            if out.iter().any(|r| r.shortcut == range.shortcut) { range.shortcut = None; }
            range.apps.retain(|a| range_of_app(&out, a).is_none());
            out.push(range);
        }
    }
    out.sort_by_key(|r| r.number);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Layout;

    fn ranges(list: &[(i32, &str)]) -> Vec<NamedRange> {
        list.iter().map(|(number, name)| NamedRange { number: *number, name: (*name).into(), ..Default::default() }).collect()
    }

    fn layout_with(ranges: &str) -> Layout {
        serde_json::from_str(&format!(r#"{{"version":1,"next_id":1,"groups":[],"ranges":{ranges}}}"#)).unwrap()
    }

    #[test]
    fn labels_use_the_name_or_the_one_based_number() {
        let r = ranges(&[(1, "Gaming")]);
        assert_eq!((label(&r, 0).as_str(), label(&r, 1).as_str(), label(&r, 2).as_str()), ("Range 1", "Gaming", "Range 3"));
    }

    #[test]
    fn naming_renaming_and_clearing() {
        let mut r = Vec::new();
        assert_eq!(set_name(&mut r, 2, "  Late \t night\n"), Ok(true));
        assert_eq!(r, ranges(&[(2, "Late night")]));
        assert_eq!(set_name(&mut r, 2, "Late night"), Ok(false));
        assert_eq!(set_name(&mut r, 0, "Work"), Ok(true));
        assert_eq!(set_name(&mut r, 2, "late NIGHT"), Ok(true), "a Range may change its own capitals");
        assert_eq!(r, ranges(&[(0, "Work"), (2, "late NIGHT")]));
        assert_eq!(set_name(&mut r, 2, " "), Ok(true));
        assert_eq!(set_name(&mut r, 2, ""), Ok(false));
        assert_eq!(r, ranges(&[(0, "Work")]));
    }

    #[test]
    fn names_are_unique_and_limited() {
        let mut r = ranges(&[(0, "Łódź")]);
        assert_eq!(set_name(&mut r, 1, "łódź"), Err(NameError::Taken));
        assert_eq!(set_name(&mut r, 1, "range 3"), Err(NameError::Taken), "the label of another Range");
        assert_eq!(set_name(&mut r, 2, &"🙂".repeat(32)), Ok(true));
        assert_eq!(set_name(&mut r, 3, &"x".repeat(33)), Err(NameError::TooLong));
        assert_eq!(r.len(), 2, "a refused name changes nothing");
    }

    #[test]
    fn a_game_folder_counts_for_every_program_in_it() {
        let folder = r"D:\Steam\steamapps\common\Some Game\";
        for bad in ["", "D:\\", "D:", r"C:\Program Files\", r"C:\WINDOWS\", r"\\server\games\x\", r"D:\a\..\b\", r"D:\a", r"D:\a\\", "D:/a/"] {
            assert_eq!(app_folder(bad), None, "{bad}");
        }
        assert_eq!((app_folder(folder).as_deref(), app_folder(r"D:\Doom\").is_some()), (Some(folder), true));
        assert_eq!((app_label(folder), app_label("doom.exe")), ("Some Game", "doom"));
        let mut r = ranges(&[(0, "Work"), (1, "Gaming")]);
        let inside = |exe: &str| exe == "game.exe";
        r[0].apps = vec!["game.exe".into(), "word.exe".into()];
        assert_eq!(linked(&r, folder, &inside), Some(0), "its program was linked by name before");
        assert_eq!(link(&mut r, folder, &inside, Some(0)), Ok(false));
        assert_eq!(link(&mut r, folder, &inside, Some(1)), Ok(true));
        assert_eq!((r[0].apps.as_slice(), r[1].apps.as_slice()), (&["word.exe".to_string()][..], &[folder.to_string()][..]));
        let shows = |path: &str| range_of_program(&r, path).map(|(n, _)| n);
        assert_eq!(shows(r"d:\steam\STEAMAPPS\common\some game\bin\x64.exe"), Some(1));
        assert_eq!(shows(r"D:\Steam\steamapps\common\Some Game 2\x64.exe"), None);
        assert_eq!(shows(r"C:\Office\WORD.EXE"), Some(0));
        let layout = layout_with(&serde_json::to_string(&r).unwrap());
        assert_eq!(layout.ranges, r, "it survives the file");
        let mut named = r.clone();
        named[0].apps.push("x64.exe".into());
        assert_eq!(range_of_program(&named, r"D:\Steam\steamapps\common\Some Game\x64.exe"), Some((0, "x64.exe")), "a name goes first");
        assert_eq!(link(&mut r, folder, &inside, None), Ok(true));
        assert!(r[1].apps.is_empty());
        assert_eq!(link(&mut r, folder, &inside, Some(5)), Err(AppError::NoName));
        r[0].apps = (0..MAX_APPS).map(|i| format!("a{i}.exe")).collect();
        assert_eq!(link(&mut r, folder, &inside, Some(0)), Err(AppError::Full));
    }

    #[test]
    fn typing_the_generic_label_clears_the_name() {
        let mut r = ranges(&[(1, "Gaming")]);
        assert_eq!(set_name(&mut r, 1, "range 2"), Ok(true));
        assert!(r.is_empty());
        assert_eq!(set_name(&mut r, 1, "Range 2"), Ok(false));
    }

    #[test]
    fn no_accepted_or_stored_name_is_lost_by_renumbering_and_a_reload() {
        for name in ["Range 2", "Range 03", "Gaming"] {
            let mut layout = Layout::new();
            layout.ranges = ranges(&[(1, name)]);
            renumber(&mut layout.ranges, &[0]);
            let back: Layout = serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
            assert_eq!(back.ranges, ranges(&[(0, name)]));
        }
    }

    #[test]
    fn names_follow_their_ranges_when_others_are_deleted() {
        let mut r = ranges(&[(0, "Work"), (2, "Gaming"), (3, "Music")]);
        renumber(&mut r, &[1]);
        assert_eq!(r, ranges(&[(0, "Work"), (1, "Gaming"), (2, "Music")]));
    }

    #[test]
    fn old_layouts_have_no_names_and_an_unnamed_layout_writes_no_key() {
        let old: Layout = serde_json::from_str(r#"{"version":1,"next_id":1,"groups":[]}"#).unwrap();
        assert!(old.ranges.is_empty());
        assert!(!serde_json::to_string(&old).unwrap().contains("ranges"));
    }

    #[test]
    fn broken_entries_are_skipped_and_the_layout_still_loads() {
        for whole in ["null", "7", r#"{"a":1}"#, "[]"] {
            assert!(layout_with(whole).ranges.is_empty(), "{whole}");
        }
        let layout = layout_with(r#"[3, {"number":"x","name":"A"}, {"name":"B"}, {"number":-1,"name":"C"}, {"number":2000000000,"name":"D"},
            {"number":4,"name":"  "}, {"number":2,"name":"Gaming"}, {"number":2,"name":"Second"}, {"number":1,"name":"GAMING"}, {"number":0,"name":"Work"}]"#);
        assert_eq!(layout.ranges, ranges(&[(0, "Work"), (2, "Gaming")]));
    }

    #[test]
    fn keys_of_a_later_build_survive_a_rename_and_a_round_trip() {
        let mut layout = layout_with(r#"[{"number":1,"name":"Gaming","look":["dark"]}]"#);
        set_name(&mut layout.ranges, 1, "Games").unwrap();
        let back: Layout = serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
        assert_eq!(back.ranges, layout.ranges);
        assert_eq!(back.ranges[0].extra["look"], serde_json::json!(["dark"]));
        assert_eq!(back.ranges[0].name, "Games");
    }

    #[test]
    fn an_app_belongs_to_one_named_range() {
        let mut r = ranges(&[(0, "Work"), (1, "Gaming")]);
        assert_eq!(set_app(&mut r, 2, "game.exe", true), Err(AppError::NoName));
        assert_eq!(set_app(&mut r, 1, r"C:\Games\Game.exe", true), Ok(true));
        assert_eq!(r[1].apps, ["Game.exe"]);
        assert_eq!(set_app(&mut r, 1, "GAME.EXE", true), Ok(false));
        assert_eq!(set_app(&mut r, 0, "game.exe", true), Err(AppError::Taken("Gaming".into())));
        assert_eq!((range_of_app(&r, "game.EXE"), range_of_app(&r, "other.exe")), (Some(1), None));
        for bad in ["", "game", ".exe", r"C:\Windows\explorer.exe", "ApplicationFrameHost.exe", "corral.exe"] {
            assert_eq!(set_app(&mut r, 0, bad, true), Err(AppError::Invalid), "{bad}");
        }
        assert_eq!(set_app(&mut r, 1, "game.exe", false), Ok(true));
        assert_eq!(set_app(&mut r, 1, "game.exe", false), Ok(false));
        for n in 0..MAX_APPS { assert_eq!(set_app(&mut r, 0, &format!("a{n}.exe"), true), Ok(true)); }
        assert_eq!(set_app(&mut r, 0, "more.exe", true), Err(AppError::Full));
        assert_eq!((app_label("Game.EXE"), app_label("é"), app_label("x")), ("Game", "é", "x"));
    }

    #[test]
    fn broken_and_doubled_apps_are_dropped_and_apps_leave_with_the_name() {
        let mut layout = layout_with(r#"[{"number":0,"name":"Work","apps":["a.exe",7,"A.EXE","readme.txt","b.exe"]},
            {"number":1,"name":"Gaming","apps":["b.exe","c.exe"]},{"number":2,"name":"Late","apps":"d.exe"}]"#);
        let apps = |l: &Layout| l.ranges.iter().map(|r| r.apps.join(" ")).collect::<Vec<_>>();
        assert_eq!(apps(&layout), ["a.exe b.exe", "c.exe", ""]);
        set_name(&mut layout.ranges, 0, "Office").unwrap();
        let back: Layout = serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
        assert_eq!(apps(&back), ["a.exe b.exe", "c.exe", ""]);
        set_name(&mut layout.ranges, 0, "").unwrap();
        assert_eq!(range_of_app(&layout.ranges, "a.exe"), None);
    }

    const NO_GLANCE: peek_keys::Config = peek_keys::Config { enabled: false, toggle: None, hold: None };

    #[test]
    fn offered_shortcuts_are_all_accepted_and_readable() {
        assert!(SHORTCUTS.iter().all(|s| combo(*s).is_some_and(|c| reserved(c).is_none())));
        assert_eq!(shortcut_label(combo(SHORTCUTS[0]).unwrap()), "Ctrl + Alt + 1");
        assert_eq!(shortcut_label(combo(SHORTCUTS[15]).unwrap()), "Ctrl + Alt + Shift + 8");
        assert_eq!(shortcut_label(Combo { mods: MOD_WIN, key: 0x7B }), "Win + F12");
    }

    #[test]
    fn a_shortcut_needs_a_name_and_goes_with_it() {
        let mut r = ranges(&[(1, "Gaming")]);
        assert_eq!(set_shortcut(&mut r, 0, Some(SHORTCUTS[0]), &NO_GLANCE), Err(ShortcutError::NoName));
        assert_eq!(set_shortcut(&mut r, 1, Some(SHORTCUTS[0]), &NO_GLANCE), Ok(true));
        assert_eq!(set_shortcut(&mut r, 1, Some(SHORTCUTS[0]), &NO_GLANCE), Ok(false));
        set_name(&mut r, 1, "Games").unwrap();
        assert_eq!(r[0].shortcut, Some(SHORTCUTS[0]), "a rename keeps it");
        set_name(&mut r, 1, "").unwrap();
        set_name(&mut r, 1, "Games").unwrap();
        assert_eq!(r[0].shortcut, None);
    }

    #[test]
    fn clashing_shortcuts_are_refused() {
        let mut r = ranges(&[(0, "Work"), (1, "Gaming")]);
        set_shortcut(&mut r, 0, Some(SHORTCUTS[0]), &NO_GLANCE).unwrap();
        let taken = |by: &str| Err(ShortcutError::Taken(by.into()));
        assert_eq!(set_shortcut(&mut r, 1, Some(SHORTCUTS[0]), &NO_GLANCE), taken("Work"));
        assert_eq!(set_shortcut(&mut r, 1, Some(peek_keys::encode(FIND)), &NO_GLANCE), taken("Find anything"));
        assert_eq!(set_shortcut(&mut r, 1, Some(peek_keys::encode(QUIT)), &NO_GLANCE), taken("Quit Corral"));
        let glance = peek_keys::Config { enabled: true, toggle: Some(peek_keys::DEFAULT_TOGGLE), hold: Some(peek_keys::DEFAULT_HOLD) };
        for c in [peek_keys::DEFAULT_TOGGLE, peek_keys::DEFAULT_HOLD] {
            assert_eq!(set_shortcut(&mut r, 1, Some(peek_keys::encode(c)), &glance), taken("Glance"));
        }
        for bad in [7, 0x41, u32::from(MOD_ALT) << 16 | 0x31] {
            assert_eq!(set_shortcut(&mut r, 1, Some(bad), &NO_GLANCE), Err(ShortcutError::Invalid));
        }
        assert_eq!(r[1].shortcut, None);
        assert_eq!(set_shortcut(&mut r, 0, None, &NO_GLANCE), Ok(true));
        assert_eq!(set_shortcut(&mut r, 1, Some(SHORTCUTS[0]), &NO_GLANCE), Ok(true));
    }

    #[test]
    fn a_bad_or_second_equal_shortcut_is_dropped_but_the_name_stays() {
        let (good, find) = (SHORTCUTS[2], peek_keys::encode(FIND));
        let layout = layout_with(&format!(r#"[{{"number":0,"name":"A","shortcut":{good}}}, {{"number":1,"name":"B","shortcut":{good}}},
            {{"number":2,"name":"C","shortcut":"x"}}, {{"number":3,"name":"D","shortcut":7}}, {{"number":4,"name":"E","shortcut":{find}}},
            {{"number":5,"name":"F","shortcut":null}}]"#));
        assert_eq!(layout.ranges.iter().map(|r| r.name.as_str()).collect::<String>(), "ABCDEF");
        assert_eq!(layout.ranges.iter().filter_map(|r| r.shortcut).collect::<Vec<_>>(), [good]);
        let back: Layout = serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
        assert_eq!(back.ranges, layout.ranges);
    }
}
