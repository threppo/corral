//! `corral.exe --install`: install without questions, for package managers (install-update-spec 6), and Corral in the
//! Start menu.

use crate::{home, removal, update};
use std::path::{Path, PathBuf};
use windows::core::{HSTRING, Interface};

/// Install this program, or replace an installed one the way an update does. Settings are never touched.
pub fn run() -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = removal::install_exe().ok_or(crate::lang::tr("There is no folder for programs (LOCALAPPDATA is not set)."))?;
    if !removal::same_path(&me, &exe) {
        let folder = home::folder_of(&exe);
        place(&me, &exe, |new| update::replace(&exe, new, &folder.join("layout.json"), &folder.join("settings.json")))?;
    }
    removal::write_own_entry(&exe).map_err(|e| crate::trf!("Corral is installed, but Windows' list of apps could not be changed: {}", e))?;
    add_to_start_menu(&exe).map_err(|e| crate::trf!("Corral is installed, but not in the Start menu: {}", e))
}

/// Copy `me` to `exe`; `replace` swaps an installed one that differs.
fn place(me: &Path, exe: &Path, replace: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let copy = |e: std::io::Error| crate::trf!("Couldn't copy Corral to {}: {}", exe.display(), e);
    let new = exe.with_file_name("corral-update.exe");
    std::fs::create_dir_all(exe.parent().unwrap_or(exe)).map_err(copy)?;
    let bytes = std::fs::read(me).map_err(copy)?;
    if std::fs::read(exe).is_ok_and(|installed| installed == bytes) {
        return Ok(());
    }
    std::fs::write(&new, bytes).map_err(copy)?;
    let result = if exe.exists() { replace(&new) } else { std::fs::rename(&new, exe).map_err(copy) };
    let _ = std::fs::remove_file(&new); // still there only after a failure
    result
}

fn start_menu_link() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs\Corral.lnk"))
}

/// A shortcut of this name that starts something else is not ours.
fn is_ours(link: &Path, exe: &Path) -> bool {
    crate::item_facts::lnk_target(&link.to_string_lossy()).is_some_and(|(target, _)| removal::same_path(Path::new(&target), exe))
}

pub fn add_to_start_menu(exe: &Path) -> Result<(), String> {
    com();
    start_menu_link().map_or(Ok(()), |link| write_link(&link, exe))
}

pub fn remove_from_start_menu(exe: &Path) -> Result<(), String> {
    com();
    start_menu_link().map_or(Ok(()), |link| remove_link(&link, exe))
}

fn com() {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
}

fn write_link(path: &Path, exe: &Path) -> Result<(), String> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    if path.exists() {
        return Ok(());
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    let save = || unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe.as_os_str()))?;
        link.SetWorkingDirectory(&HSTRING::from(exe.parent().unwrap_or(exe).as_os_str()))?;
        link.SetDescription(&crate::lang::w("Organize your desktop icons"))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(path.as_os_str()), true)
    };
    save().map_err(|e| e.message())
}

fn remove_link(path: &Path, exe: &Path) -> Result<(), String> {
    if path.exists() && is_ours(path, exe) { std::fs::remove_file(path).map_err(|e| e.to_string()) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("corral-{name}-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_first_install_copies_and_a_later_one_replaces() {
        let dir = folder("install");
        let (me, exe) = (dir.join("download.exe"), dir.join("Programs").join("Corral").join("corral.exe"));
        let new = exe.with_file_name("corral-update.exe");
        std::fs::write(&me, "one").unwrap();
        place(&me, &exe, |_| panic!("nothing to replace")).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "one");
        place(&me, &exe, |_| panic!("the same program again")).unwrap();
        std::fs::write(&me, "two").unwrap();
        place(&me, &exe, |new| std::fs::rename(new, &exe).map_err(|e| e.to_string())).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "two");
        std::fs::write(&me, "three").unwrap();
        assert_eq!(place(&me, &exe, |_| Err("busy".into())), Err("busy".into()));
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "two");
        assert!(me.exists() && !new.exists(), "the download stays, no half copy is left");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_start_menu_shortcut_is_made_once_and_only_ours_is_removed() {
        com();
        let dir = folder("start-menu");
        let (exe, other, link) = (dir.join("corral.exe"), dir.join("other.exe"), dir.join("Programs").join("Corral.lnk"));
        std::fs::write(&exe, "x").unwrap();
        std::fs::write(&other, "x").unwrap();
        write_link(&link, &exe).unwrap();
        assert!(is_ours(&link, &exe) && !is_ours(&link, &other));
        write_link(&link, &other).unwrap();
        assert!(is_ours(&link, &exe), "an existing shortcut is left alone");
        remove_link(&link, &other).unwrap();
        assert!(link.exists());
        remove_link(&link, &exe).unwrap();
        assert!(!link.exists());
        remove_link(&link, &exe).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
