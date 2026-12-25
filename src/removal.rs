//! Corral in Windows' list of apps, and removing it (install-update-spec 3).

use crate::{autostart, dialog, instance, update};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, HWND};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_SZ, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW};
use windows::core::{HSTRING, PCWSTR, w};

/// The row on Settings > About.
pub const ROW: &str = "Remove Corral";
const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Corral";

/// `%LOCALAPPDATA%\Programs\Corral\corral.exe`, where "Use on my desktop" installs it.
pub fn install_exe() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("Programs").join("Corral").join("corral.exe"))
}

/// One file can have two names: a folder's short name (`RUNNER~1`) comes from the environment, while Windows puts the
/// long one in shortcuts and in the list of processes.
pub fn same_path(a: &Path, b: &Path) -> bool {
    let text = |p: &Path| p.to_string_lossy().to_lowercase();
    text(a) == text(b) || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if text(&a) == text(&b))
}

fn is_installed(exe: &Path) -> bool {
    install_exe().is_some_and(|i| same_path(&i, exe))
}

pub fn write_own_entry(exe: &Path) -> windows::core::Result<()> {
    write_entry(KEY, exe)
}

/// Put this Corral in Settings > Apps, or bring its entry up to date. Call when it starts on the real desktop.
pub fn list_in_windows() {
    let Ok(exe) = std::env::current_exe() else { return };
    if is_installed(&exe) {
        if let Err(e) = write_entry(KEY, &exe) {
            crate::app::log(&format!("apps list: {e}"));
        }
    }
}

fn write_entry(key: &str, exe: &Path) -> windows::core::Result<()> {
    let key = HSTRING::from(key);
    let program = exe.to_string_lossy().into_owned();
    let folder = exe.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let kilobytes = std::fs::metadata(exe).map(|m| (m.len() / 1024) as u32).unwrap_or(0);
    for (name, value) in [
        ("DisplayName", "Corral".to_string()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").to_string()),
        ("Publisher", "Corral project".to_string()),
        ("DisplayIcon", program.clone()),
        ("InstallLocation", folder),
        ("UninstallString", format!("\"{program}\" --uninstall")),
        ("QuietUninstallString", format!("\"{program}\" --uninstall --quiet")),
        ("URLInfoAbout", update::PROJECT.to_string()),
    ] {
        let text: Vec<u16> = value.encode_utf16().chain([0]).collect();
        // SAFETY: the length is that of `text` in bytes.
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, &HSTRING::from(name), REG_SZ.0, Some(text.as_ptr().cast()), (text.len() * 2) as u32) }.ok()?;
    }
    for (name, value) in [("NoModify", 1u32), ("NoRepair", 1), ("EstimatedSize", kilobytes)] {
        // SAFETY: a DWORD is 4 bytes.
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, &HSTRING::from(name), REG_DWORD.0, Some((&raw const value).cast()), 4) }.ok()?;
    }
    Ok(())
}

fn read_entry(key: &str, name: &str) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut size = std::mem::size_of_val(&text) as u32;
    // SAFETY: `size` is that of `text` in bytes.
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size)) }.ok().ok()?;
    Some(String::from_utf16_lossy(&text[..text.iter().position(|c| *c == 0)?]))
}

/// Only an entry that names this program.
fn delete_entry(key: &str, exe: &Path) -> Result<(), String> {
    if read_entry(key, "DisplayIcon").is_none_or(|icon| !same_path(Path::new(&icon), exe)) {
        return Ok(());
    }
    let result = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) };
    if result.is_ok() || result == ERROR_FILE_NOT_FOUND { Ok(()) } else { Err(result.to_hresult().message()) }
}

fn question(can_remove_settings: bool) -> dialog::DialogSpec {
    let mut spec = dialog::DialogSpec::new(
        crate::lang::tr("Remove Corral?"),
        crate::lang::tr("Windows shows its own desktop icons again. Your files, folders and shortcuts stay where they are."),
        crate::lang::tr("Remove"),
    );
    spec.primary.danger = true;
    if can_remove_settings {
        spec.checks = vec![dialog::Checkbox::new(crate::lang::tr("Keep my Corrals and settings, in case I come back"), true)];
    }
    spec
}

/// Ask, then remove. `true` = done: the caller must end without saving anything.
pub fn run(owner: HWND, light: bool, layout: &Path, settings: &Path) -> bool {
    // Files given on the command line can lie in any folder, so only Corral's own folder is ever offered.
    // A portable folder can be on a drive without a Recycle Bin, so it is left to the user.
    let portable = crate::home::is_portable();
    let own_folder = layout == crate::default_layout_path() && settings == crate::settings::default_path() && !portable;
    let answer = dialog::show(owner, light, question(own_folder));
    if answer.action != dialog::Action::Primary {
        return false;
    }
    let keep = answer.checks.first().copied().unwrap_or(true);
    let outcome = std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| remove(&exe, own_folder && !keep));
    match outcome {
        Ok(left) => {
            let mut text = String::from(match (portable, keep) {
                (true, _) => crate::lang::tr("Your Corrals and settings are still in the corral-data folder beside the program."),
                (false, true) => crate::lang::tr("Your Corrals and settings are kept for the next time."),
                (false, false) => crate::lang::tr("Your settings are in the Recycle Bin."),
            });
            for line in left {
                text.push('\n');
                text.push_str(&line);
            }
            dialog::notice(owner, light, crate::lang::tr("Corral is removed"), &text);
            true
        }
        Err(why) => {
            dialog::notice(owner, light, crate::lang::tr("Corral wasn't removed"), &why);
            false
        }
    }
}

/// Remove without a question, for package managers. Corrals and settings are kept.
pub fn run_quiet() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    for line in remove(&exe, false)? {
        eprintln!("corral: {line}");
    }
    Ok(())
}

/// `Ok` holds what the user has to know or do by hand.
fn remove(exe: &Path, settings_too: bool) -> Result<Vec<String>, String> {
    instance::quit(exe)?;
    let mut left = Vec::new();
    if let Err(e) = autostart::remove_for(exe) {
        left.push(crate::trf!("Start with Windows could not be turned off: {}. Delete the task Corral in Task Scheduler.", e));
    }
    if settings_too {
        if let Some(folder) = crate::default_layout_path().parent().filter(|f| f.is_dir()) {
            if recycle(folder).is_err() || folder.exists() {
                left.push(crate::trf!("The settings could not be moved to the Recycle Bin. Delete this folder yourself: {}", folder.display()));
            }
        }
    }
    autostart::remove_logs();
    if !is_installed(exe) {
        left.push(crate::trf!("You can delete the program now: {}", exe.display()));
        return Ok(left);
    }
    if let Err(e) = delete_entry(KEY, exe) {
        left.push(crate::trf!("The entry in Windows' list of apps could not be removed: {}", e));
    }
    if let Err(e) = crate::install::remove_from_start_menu(exe) {
        left.push(crate::trf!("The Start menu shortcut could not be deleted: {}", e));
    }
    if let Err(e) = remove_program(exe, &std::env::temp_dir()) {
        left.push(crate::trf!("The program could not be removed: {}. Delete it yourself: {}", e, exe.display()));
    }
    Ok(left)
}

/// The three files Corral puts in its folder, and the folder only when nothing else is in it. A running program cannot
/// be deleted but can be moved: it goes to the Temp folder.
fn remove_program(exe: &Path, temp: &Path) -> std::io::Result<()> {
    for name in ["corral-previous.exe", "corral-update.exe"] {
        let _ = std::fs::remove_file(exe.with_file_name(name));
    }
    std::fs::rename(exe, temp.join(format!("corral-removed-{}.exe", std::process::id())))?;
    if let Some(folder) = exe.parent() {
        let _ = std::fs::remove_dir(folder); // refuses when anything is left
    }
    Ok(())
}

fn recycle(folder: &Path) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
    use windows::Win32::UI::Shell::{
        FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation, IShellItem,
        SHCreateItemFromParsingName,
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        operation.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOFX_RECYCLEONDELETE)?;
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(folder.as_os_str()), None)?;
        operation.DeleteItem(&item, None)?;
        operation.PerformOperations()
    }
}

/// Open an address of this project in the browser.
pub fn browse(owner: HWND, address: &str) {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    unsafe { ShellExecuteW(owner, w!("open"), &HSTRING::from(address), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_corrals_own_files_are_removed() {
        let base = std::env::temp_dir().join(format!("corral-remove-test-{}", std::process::id()));
        let (dir, temp) = (base.join("Corral"), base.join("temp"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&temp).unwrap();
        for name in ["corral.exe", "corral-previous.exe", "corral-update.exe", "corral-before-0.5.0.exe"] {
            std::fs::write(dir.join(name), name).unwrap();
        }
        remove_program(&dir.join("corral.exe"), &temp).unwrap();
        let rest: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(rest, ["corral-before-0.5.0.exe"], "somebody else's file keeps the folder");
        std::fs::remove_file(dir.join("corral-before-0.5.0.exe")).unwrap();
        std::fs::write(dir.join("corral.exe"), "again").unwrap();
        std::fs::remove_dir_all(&temp).unwrap();
        std::fs::create_dir_all(&temp).unwrap();
        remove_program(&dir.join("corral.exe"), &temp).unwrap();
        assert!(!dir.exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_short_folder_name_is_the_same_place() {
        use windows::Win32::Storage::FileSystem::GetShortPathNameW;
        let dir = std::env::temp_dir().join(format!("corral-short-name-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (exe, other) = (dir.join("corral.exe"), dir.join("other.exe"));
        std::fs::write(&exe, "x").unwrap();
        std::fs::write(&other, "x").unwrap();
        let mut short = [0u16; 512];
        let len = unsafe { GetShortPathNameW(&HSTRING::from(dir.as_os_str()), Some(&mut short)) } as usize;
        let short = PathBuf::from(String::from_utf16_lossy(&short[..len])); // the long name when the drive has no short ones
        assert!(same_path(&short.join("Corral.EXE"), &exe));
        assert!(!same_path(&short.join("corral.exe"), &other));
        assert!(!same_path(&exe, &dir.join("missing.exe")));
        assert!(same_path(&dir.join("missing.exe"), &dir.join("Missing.exe")), "gone files compare by name");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn settings_are_kept_unless_asked_and_never_offered_for_other_folders() {
        assert!(question(true).checks[0].checked);
        assert!(question(false).checks.is_empty());
        assert!(question(true).primary.danger);
    }

    /// Writes one key of the current user for a moment: `cargo test --offline apps_list -- --ignored`.
    #[test]
    #[ignore]
    fn the_apps_list_entry_is_written_and_only_its_own_is_deleted() {
        let key = format!("{KEY}Test-{}", std::process::id());
        let exe = std::env::current_exe().unwrap();
        write_entry(&key, &exe).unwrap();
        assert_eq!(read_entry(&key, "DisplayVersion").as_deref(), Some(env!("CARGO_PKG_VERSION")));
        assert_eq!(read_entry(&key, "UninstallString"), Some(format!("\"{}\" --uninstall", exe.display())));
        assert_eq!(read_entry(&key, "QuietUninstallString"), Some(format!("\"{}\" --uninstall --quiet", exe.display())));
        delete_entry(&key, Path::new(r"C:\Other\corral.exe")).unwrap();
        assert!(read_entry(&key, "DisplayName").is_some(), "another program's entry stays");
        delete_entry(&key, &exe).unwrap();
        assert_eq!(read_entry(&key, "DisplayName"), None);
        delete_entry(&key, &exe).unwrap();
    }
}
