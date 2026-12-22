//! Which program a desktop icon opens, as an entry for a Range's app list (named-ranges-spec 11). Reads the
//! shortcut and the game lists Steam and Epic keep; starts nothing and changes nothing.

use crate::range_names::{app_folder, app_name};
use std::path::{Path, PathBuf};

/// What a shortcut asks for, before anything is looked up.
#[derive(Debug, PartialEq, Eq)]
enum Opens {
    Program(String),
    Steam(String),
    Epic(String),
}

/// The entry for the item at `path`: a program's file name, or the folder of a game. `None` = not a program, or a
/// game that is not installed.
pub fn entry_of(path: &str) -> Option<String> {
    match opens(path)? {
        Opens::Program(exe) => Some(exe),
        Opens::Steam(id) => entry_for_folder(&steam_folder(&steam_root()?, &id)?),
        Opens::Epic(name) => entry_for_folder(&epic_folder(&epic_manifests()?, &name)?),
    }
}

fn opens(path: &str) -> Option<Opens> {
    let ending = path.rsplit_once('.')?.1.to_lowercase();
    match ending.as_str() {
        "exe" => app_name(path).map(Opens::Program),
        "lnk" => {
            let (target, arguments) = crate::item_facts::lnk_target(path)?;
            of_command(&target, &arguments)
        }
        "url" => of_url(&crate::item_facts::read_internet_shortcut(path)?),
        _ => None,
    }
}

fn number(text: &str) -> Option<String> {
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then_some(digits)
}

fn of_url(url: &str) -> Option<Opens> {
    let (scheme, rest) = url.split_once("://")?;
    match scheme.to_lowercase().as_str() {
        "steam" => {
            let (verb, id) = rest.split_once('/')?;
            matches!(verb.to_lowercase().as_str(), "rungameid" | "run" | "launch").then(|| number(id)).flatten().map(Opens::Steam)
        }
        // apps/<namespace>%3A<item>%3A<app name>?action=launch, or only the app name
        "com.epicgames.launcher" => {
            let app = rest.strip_prefix("apps/")?.split(['?', '/']).next()?.replace("%3a", ":").replace("%3A", ":");
            app.rsplit(':').next().filter(|n| !n.is_empty()).map(|n| Opens::Epic(n.into()))
        }
        _ => None,
    }
}

fn of_command(target: &str, arguments: &str) -> Option<Opens> {
    let exe = app_name(target)?;
    let after = |flag: &str| {
        let mut words = arguments.split_whitespace();
        words.find(|w| w.eq_ignore_ascii_case(flag)).and_then(|_| words.next()).map(|w| w.trim_matches('"').to_string())
    };
    if exe.eq_ignore_ascii_case("steam.exe") {
        if let Some(id) = after("-applaunch").and_then(|id| number(&id)) { return Some(Opens::Steam(id)); }
        if let Some(game) = arguments.split_whitespace().find_map(|w| of_url(w.trim_matches('"'))) { return Some(game); }
    }
    // Discord and others: "Update.exe --processStart Discord.exe"
    if let Some(started) = after("--processStart").and_then(|p| app_name(&p)) { return Some(Opens::Program(started)); }
    Some(Opens::Program(exe))
}

/// `"key"   "value"` lines of Steam's files, with `\\` for one backslash.
fn vdf_values<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = String> + 'a {
    text.lines().filter_map(move |line| {
        let mut parts = line.trim().splitn(5, '"');
        let (_, name, _, value) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        name.eq_ignore_ascii_case(key).then(|| value.replace("\\\\", "\\"))
    })
}

/// The folder of game `id` in any of the Steam libraries.
fn steam_folder(root: &Path, id: &str) -> Option<PathBuf> {
    let list = std::fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")).unwrap_or_default();
    std::iter::once(root.to_path_buf()).chain(vdf_values(&list, "path").map(PathBuf::from)).find_map(|library| {
        let apps = library.join("steamapps");
        let manifest = std::fs::read_to_string(apps.join(format!("appmanifest_{id}.acf"))).ok()?;
        let folder = vdf_values(&manifest, "installdir").next().filter(|f| !f.is_empty() && !f.contains(['\\', '/', ':']) && f != "..")?;
        Some(apps.join("common").join(folder)).filter(|p| p.is_dir())
    })
}

fn epic_folder(manifests: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(manifests).ok()?.flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e.eq_ignore_ascii_case("item")))
        .filter_map(|f| serde_json::from_slice::<serde_json::Value>(&std::fs::read(f.path()).ok()?).ok())
        .find(|game| game["AppName"].as_str() == Some(name))
        .and_then(|game| game["InstallLocation"].as_str().map(PathBuf::from)).filter(|p| p.is_dir())
}

/// Windows names a running program by its real path, so links in the way are followed here too.
fn entry_for_folder(folder: &Path) -> Option<String> {
    let real = std::fs::canonicalize(folder).ok()?.to_string_lossy().into_owned();
    app_folder(&format!("{}\\", real.strip_prefix(r"\\?\").unwrap_or(&real).trim_end_matches('\\')))
}

fn steam_root() -> Option<PathBuf> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::w;
    let mut text = [0u16; 1024];
    let mut size = std::mem::size_of_val(&text) as u32;
    let read = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Valve\\Steam"), w!("SteamPath"), RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size))
    };
    if read != ERROR_SUCCESS { return None; }
    let end = text.iter().position(|c| *c == 0).unwrap_or(0);
    (end > 0).then(|| PathBuf::from(String::from_utf16_lossy(&text[..end]).replace('/', "\\")))
}

fn epic_manifests() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("ProgramData")?).join("Epic\\EpicGamesLauncher\\Data\\Manifests"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_say_what_they_open() {
        let steam = |id: &str| Some(Opens::Steam(id.into()));
        let program = |exe: &str| Some(Opens::Program(exe.into()));
        assert_eq!(of_url("steam://rungameid/12345"), steam("12345"));
        assert_eq!(of_url("STEAM://run/10//-novid/"), steam("10"));
        assert_eq!(of_url("com.epicgames.launcher://apps/ns%3Aitem%3ASugar?action=launch&silent=true"), Some(Opens::Epic("Sugar".into())));
        assert_eq!(of_url("com.epicgames.launcher://apps/Fortnite?action=launch"), Some(Opens::Epic("Fortnite".into())));
        for other in ["https://example.org/a.exe", "steam://open/games", "steam://rungameid/", "com.epicgames.launcher://store"] {
            assert_eq!(of_url(other), None, "{other}");
        }
        assert_eq!(of_command(r"C:\Games\Doom\doom.exe", ""), program("doom.exe"));
        assert_eq!(of_command(r"C:\Steam\steam.exe", "-silent -applaunch 730 -novid"), steam("730"));
        assert_eq!(of_command(r"C:\Steam\Steam.exe", "\"steam://rungameid/730\""), steam("730"));
        assert_eq!(of_command(r"C:\Steam\steam.exe", ""), program("steam.exe"));
        assert_eq!(of_command(r"C:\u\Discord\Update.exe", "--processStart Discord.exe"), program("Discord.exe"));
        assert_eq!(of_command(r"C:\Windows\explorer.exe", ""), None);
        assert_eq!(of_command(r"C:\Users\me\notes.txt", ""), None);
        assert_eq!((opens("C:\\a\\report.pdf"), opens("C:\\a\\setup")), (None, None));
    }

    #[test]
    fn games_are_found_in_the_steam_and_epic_lists() {
        let root = std::env::temp_dir().join(format!("corral-item-app-{}", std::process::id()));
        let (steam, other) = (root.join("Steam"), root.join("Library"));
        for dir in [steam.join("steamapps\\common\\First"), other.join("steamapps\\common\\Second Game"), root.join("Epic")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let escaped = |p: &Path| p.to_string_lossy().replace('\\', "\\\\");
        let write = |path: PathBuf, text: String| std::fs::write(path, text).unwrap();
        write(steam.join("steamapps\\libraryfolders.vdf"), format!("\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n", escaped(&other)));
        write(steam.join("steamapps\\appmanifest_1.acf"), "\"AppState\"\n{\n\t\"installdir\"\t\t\"First\"\n}\n".into());
        write(other.join("steamapps\\appmanifest_2.acf"), "\t\"installdir\"\t\t\"Second Game\"\n".into());
        write(other.join("steamapps\\appmanifest_3.acf"), "\t\"installdir\"\t\t\"..\"\n".into());
        write(other.join("steamapps\\appmanifest_4.acf"), "\t\"installdir\"\t\t\"Removed\"\n".into());
        write(root.join("Epic\\a.item"), format!("{{\"AppName\":\"Sugar\",\"InstallLocation\":\"{}\"}}", escaped(&other)));
        write(root.join("Epic\\b.item"), "not json".into());
        assert_eq!(steam_folder(&steam, "1"), Some(steam.join("steamapps\\common\\First")));
        assert_eq!(steam_folder(&steam, "2"), Some(other.join("steamapps\\common\\Second Game")));
        assert_eq!([steam_folder(&steam, "3"), steam_folder(&steam, "4"), steam_folder(&steam, "5")], [None, None, None]);
        assert_eq!(epic_folder(&root.join("Epic"), "Sugar"), Some(other.clone()));
        assert_eq!(epic_folder(&root.join("Epic"), "sugar"), None);
        let entry = entry_for_folder(&other).unwrap();
        assert!(entry.ends_with("\\Library\\") && !entry.starts_with('\\'), "{entry}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
