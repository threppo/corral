//! The language of everything Corral writes. English is in the code; `lang/pl.txt` holds the Polish next to it.
//!
//! [`tr`] looks a text up by its English form, [`trf!`] fills one in like `format!`. A text without a translation
//! stays English, and a test keeps both sides complete. Texts the user wrote are never looked up.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::core::HSTRING;

/// Shown text is Polish. Off until [`init`], so tests and tools speak English.
static POLISH: AtomicBool = AtomicBool::new(false);
static TEXTS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    entries(include_str!("lang/pl.txt")).collect()
});

/// The values of the setting: as Windows, English, Polish.
pub const CHOICES: &[(&str, i64)] = &[("Same as Windows", 0), ("English", 1), ("Polski", 2)];

fn entries(file: &str) -> impl Iterator<Item = (String, String)> + '_ {
    let plain = |s: &str| s.replace("\\n", "\n").replace("\\t", "\t");
    file.lines().filter(|l| !l.starts_with('#')).filter_map(move |l| l.split_once(" ⇒ ").map(|(en, pl)| (plain(en), plain(pl))))
}

/// Speak the language the setting asks for. Returns whether it changed.
pub fn init(setting: u32) -> bool {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    const LANG_POLISH: u16 = 0x15;
    let polish = match setting {
        1 => false,
        2 => true,
        // SAFETY: a plain query.
        _ if cfg!(test) => false, // tests read English whatever this PC speaks
        _ => (unsafe { GetUserDefaultUILanguage() }) & 0x3ff == LANG_POLISH,
    };
    POLISH.swap(polish, Relaxed) != polish
}

pub fn polish() -> bool {
    POLISH.load(Relaxed)
}

/// `text` in the language shown.
pub fn tr(text: &str) -> &str {
    if polish() { TEXTS.get(text).map_or(text, String::as_str) } else { text }
}

/// [`tr`] for a word that is an action here and a name elsewhere: `key` finds the translation, English keeps `text`.
pub fn tr_as<'a>(key: &str, text: &'a str) -> &'a str {
    if polish() { TEXTS.get(key).map_or(text, String::as_str) } else { text }
}

/// [`tr`] for a Windows menu or title.
pub fn w(text: &str) -> HSTRING {
    HSTRING::from(tr(text))
}

/// `format!` whose pattern is looked up first. Only plain `{}` places.
#[macro_export]
macro_rules! trf {
    ($pattern:literal $(, $value:expr)* $(,)?) => {
        if $crate::lang::polish() {
            $crate::lang::fill($crate::lang::tr($pattern), &[$(&$value as &dyn std::fmt::Display),*])
        } else {
            format!($pattern $(, $value)*)
        }
    };
}

/// Fill `{}` in order, `{0}` by place, and `{0:one|few|many}` with the word that goes with the number in place 0.
pub fn fill(pattern: &str, values: &[&dyn Display]) -> String {
    let (mut out, mut rest, mut next) = (String::new(), pattern, 0);
    while let Some((before, tail)) = rest.split_once('{') {
        out.push_str(before);
        let Some((place, after)) = tail.split_once('}') else {
            out.push('{');
            rest = tail;
            continue;
        };
        rest = after;
        let (number, words) = place.split_once(':').unwrap_or((place, ""));
        let at = if number.is_empty() { next += 1; next - 1 } else { number.parse().unwrap_or(usize::MAX) };
        let Some(value) = values.get(at) else { continue };
        if words.is_empty() {
            out.push_str(&value.to_string());
        } else {
            out.push_str(words.split('|').nth(plural(value.to_string().parse().unwrap_or(5))).unwrap_or(words));
        }
    }
    out.push_str(rest);
    out
}

/// Which Polish form goes with `n`: 0 for 1, 1 for 2-4 but not 12-14, 2 for the rest.
fn plural(n: u64) -> usize {
    match n {
        1 => 0,
        _ if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) => 1,
        _ => 2,
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn numbers_pick_their_word() {
        let icons = |n: usize| fill("{} {0:ikona|ikony|ikon}", &[&n]);
        assert_eq!([1, 2, 4, 5, 12, 21, 22, 104, 112].map(icons),
            ["1 ikona", "2 ikony", "4 ikony", "5 ikon", "12 ikon", "21 ikon", "22 ikony", "104 ikony", "112 ikon"]);
        assert_eq!(fill("{1} przed {0}, {}", &[&"a", &"b"]), "b przed a, a");
        assert_eq!(fill("{ bez końca {}", &[&1]), "", "never loops");
    }

    #[test]
    fn the_translation_is_complete_and_fits_the_code() {
        let file = include_str!("lang/pl.txt");
        let mut seen: HashMap<String, String> = HashMap::new();
        let mut wrong = Vec::new();
        for (en, pl) in entries(file) {
            let places = |s: &str| {
                let (mut found, mut next) = (Vec::new(), 0);
                for p in s.split('{').skip(1).filter_map(|p| p.split_once('}')) {
                    let n = p.0.split(':').next().unwrap();
                    found.push(if n.is_empty() { next += 1; next - 1 } else { n.parse::<usize>().unwrap() });
                }
                found.sort();
                found.dedup();
                found
            };
            if places(&en) != places(&pl) { wrong.push(format!("places differ: {en}")) }
            if en.starts_with(' ') != pl.starts_with(' ') || en.ends_with(' ') != pl.ends_with(' ') { wrong.push(format!("spaces differ: {en}")) }
            if en.contains('\t') != pl.contains('\t') { wrong.push(format!("shortcut lost: {en}")) }
            if seen.insert(en.clone(), pl.clone()).is_some_and(|old| old != pl) { wrong.push(format!("translated twice: {en}")) }
        }
        for line in file.lines().filter(|l| !l.is_empty() && !l.starts_with('#') && !l.contains(" ⇒ ")) { wrong.push(format!("not a pair: {line}")) }
        // every text the code asks for is there
        for (path, text) in used().into_iter().chain(crate::settings_ui::page_texts()) { if !seen.contains_key(&text) { wrong.push(format!("{path}: no Polish for {text:?}")) } }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The texts inside `tr("…")`, `lang::w("…")` and `trf!("…")` all over the code.
    fn used() -> Vec<(String, String)> {
        fn walk(dir: &std::path::Path, out: &mut Vec<(String, String)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() { walk(&path, out); continue }
                if path.extension().is_none_or(|e| e != "rs") || path.ends_with("lang.rs") { continue }
                let source = std::fs::read_to_string(&path).unwrap();
                for call in ["tr(", "lang::w(", "trf!("] {
                    for (at, _) in source.match_indices(call) {
                        if source[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') { continue }
                        let Some(text) = source[at + call.len()..].trim_start().strip_prefix('"') else { continue };
                        let mut end = 0;
                        let bytes = text.as_bytes();
                        while bytes[end] != b'"' { end += if bytes[end] == b'\\' { 2 } else { 1 } }
                        out.push((path.file_name().unwrap().to_string_lossy().into_owned(), plain(&text[..end])));
                    }
                }
            }
        }
        let mut out = Vec::new();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
        assert!(out.len() > 300, "the search found nothing");
        out
    }

    /// A Rust literal as the text it stands for.
    fn plain(source: &str) -> String {
        let mut out = String::new();
        let mut chars = source.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '\\' { out.push(c); continue }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('u') => {
                    let code: String = chars.by_ref().skip(1).take_while(|c| *c != '}').collect();
                    out.push(char::from_u32(u32::from_str_radix(&code, 16).unwrap()).unwrap());
                }
                Some('\r' | '\n') => while chars.peek().is_some_and(|c| c.is_whitespace()) { chars.next(); },
                Some(c) => out.push(c),
                None => {}
            }
        }
        out
    }
}
