//! The Corral processes that run from one program file: end them the orderly way and start Corral again as it was
//! (install-update-spec 2 and 3). A Corral from another file is never touched.

use crate::app_process::Process;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE, WM_HOTKEY};
use windows::core::{PCWSTR, w};

/// How Corral was running, to start it the same way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Was {
    NotRunning,
    Preview,
    Desktop,
}

/// Every other process that runs from `exe`, the watchdog included.
fn others(exe: &Path) -> Vec<u32> {
    let Some(name) = exe.file_name().map(|n| n.to_string_lossy().to_lowercase()) else { return Vec::new() };
    let mut pids = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return pids };
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
            if entry.th32ProcessID != std::process::id() && String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase() == name {
                pids.push(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    pids.retain(|pid| Process::open(*pid).and_then(|p| p.path()).is_some_and(|path| crate::removal::same_path(Path::new(&path), exe)));
    pids
}

/// Top-level windows of `class` that belong to one of `pids`.
fn windows_of(class: PCWSTR, pids: &[u32]) -> Vec<(HWND, u32)> {
    let mut found = Vec::new();
    let mut after = HWND::default();
    while let Ok(hwnd) = unsafe { FindWindowExW(HWND::default(), after, class, None) } {
        if hwnd.is_invalid() {
            break;
        }
        after = hwnd;
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pids.contains(&pid) {
            found.push((hwnd, pid));
        }
    }
    found
}

/// Whether another process of `exe` runs Corral, on the desktop or in a preview.
pub fn is_running(exe: &Path) -> bool {
    !windows_of(w!("CorralMessage"), &others(exe)).is_empty()
}

fn wait(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Close every other Corral of `exe` and wait until it is gone. `Err` = something is still open; Corral itself is
/// asked last, so a Settings window that does not close leaves it running.
pub fn quit(exe: &Path) -> Result<Was, String> {
    let settings = windows_of(w!("CorralSettings"), &others(exe));
    for (hwnd, _) in &settings {
        unsafe { let _ = PostMessageW(*hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)); }
    }
    if !wait(Duration::from_secs(5), || { let pids = others(exe); settings.iter().all(|(_, pid)| !pids.contains(pid)) }) {
        return Err(crate::lang::tr("Another Corral Settings window is still open. Close it and try again.").into());
    }
    let pids = others(exe);
    let engines = windows_of(w!("CorralMessage"), &pids);
    let previews = windows_of(w!("CorralPreview"), &pids);
    let was = if engines.iter().any(|(_, pid)| !previews.iter().any(|(_, p)| p == pid)) {
        Was::Desktop
    } else if engines.is_empty() {
        Was::NotRunning
    } else {
        Was::Preview
    };
    for (hwnd, _) in &engines {
        // what its Exit command and Ctrl+Alt+Shift+Q do: it saves, then shows the desktop icons again
        unsafe { let _ = PostMessageW(*hwnd, WM_HOTKEY, WPARAM(crate::app::HOTKEY_QUIT as usize), LPARAM(0)); }
    }
    if !wait(Duration::from_secs(20), || others(exe).is_empty()) {
        return Err(crate::lang::tr("Corral is still busy, for example with an open window or menu. Close it and try again.").into());
    }
    Ok(was)
}

/// Start `exe` as it ran before. `None` when it was not running.
pub fn start(exe: &Path, was: Was, layout: &Path, settings: &Path) -> std::io::Result<Option<Child>> {
    let mode: &[&str] = match was {
        Was::NotRunning => return Ok(None),
        Was::Preview => &["--preview"],
        Was::Desktop => &["--desktop", "--autostart"],
    };
    Command::new(exe).args(mode).arg("--settings-path").arg(settings).arg("--layout").arg(layout)
        .env(crate::watchdog::WATCHED_START, "1")
        .creation_flags(DETACHED_PROCESS.0 | CREATE_NEW_PROCESS_GROUP.0)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map(Some)
}

/// It has its window within 15 s and is still there 3 s later.
pub fn settled(child: &mut Child) -> bool {
    let pid = [child.id()];
    let shown = wait(Duration::from_secs(15), || {
        !matches!(child.try_wait(), Ok(None)) || !windows_of(w!("CorralMessage"), &pid).is_empty()
    });
    if !shown || windows_of(w!("CorralMessage"), &pid).is_empty() {
        return false;
    }
    std::thread::sleep(Duration::from_secs(3));
    matches!(child.try_wait(), Ok(None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_processes_of_this_very_file_count() {
        let me = std::env::current_exe().unwrap();
        assert!(!others(&me).contains(&std::process::id()), "never this one");
        let root = std::env::var("SystemRoot").unwrap();
        let cmd = Path::new(&root).join("System32").join("cmd.exe");
        let mut child = Command::new(&cmd).args(["/c", "pause"]).stdin(Stdio::piped()).stdout(Stdio::null())
            .creation_flags(0x0800_0000).spawn().unwrap();
        let found = others(&cmd).contains(&child.id());
        let elsewhere = others(Path::new(r"C:\Other\cmd.exe")).contains(&child.id());
        let _ = child.kill();
        let _ = child.wait();
        assert!(found);
        assert!(!elsewhere, "same name, another folder");
    }

    #[test]
    fn a_program_that_ends_at_once_did_not_settle() {
        let mut child = Command::new("cmd").args(["/c", "exit"]).creation_flags(0x0800_0000).spawn().unwrap();
        assert!(!settled(&mut child));
    }

    #[test]
    fn nothing_starts_when_nothing_ran() {
        let none = Path::new(r"C:\no such file.exe");
        assert!(start(none, Was::NotRunning, none, none).unwrap().is_none());
    }
}
