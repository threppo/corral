//! Which program a window belongs to (named-ranges-spec 5).

use std::cell::RefCell;
use windows::Win32::Foundation::{BOOL, CloseHandle, HANDLE, HWND, LPARAM, STILL_ACTIVE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetExitCodeProcess, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PWSTR};

/// Windows draws a Store app inside a window of this program.
const FRAME: &str = "ApplicationFrameWindow";

/// An open process handle. While it is held, Windows does not give the process id to another program.
pub struct Process(HANDLE);

impl Drop for Process {
    fn drop(&mut self) {
        unsafe { let _ = CloseHandle(self.0); }
    }
}

impl Process {
    pub fn open(pid: u32) -> Option<Self> {
        unsafe {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid)
                .or_else(|_| OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)).ok().map(Self)
        }
    }

    pub fn path(&self) -> Option<String> {
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        unsafe { QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len) }.ok()?;
        Some(String::from_utf16_lossy(&path[..len as usize]))
    }

    pub fn ended(&self) -> bool {
        match unsafe { WaitForSingleObject(self.0, 0) } {
            WAIT_OBJECT_0 => true,
            WAIT_TIMEOUT => false,
            // no right to wait (a protected game): its exit code tells too
            _ => {
                let mut code = 0u32;
                unsafe { GetExitCodeProcess(self.0, &mut code) }.is_ok() && code != STILL_ACTIVE.0 as u32
            }
        }
    }
}

/// The process behind `hwnd`. `Err(true)` = a Store app whose own window is not there yet, so ask again.
pub fn of_window(hwnd: HWND) -> Result<u32, bool> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)); }
    if pid == 0 { return Err(false); }
    let mut class = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut class) }.max(0) as usize;
    if String::from_utf16_lossy(&class[..n]) != FRAME { return Ok(pid); }
    let mut found = (pid, 0u32);
    unsafe extern "system" fn child(hwnd: HWND, found: LPARAM) -> BOOL {
        let found = unsafe { &mut *(found.0 as *mut (u32, u32)) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)); }
        if pid != 0 && pid != found.0 { found.1 = pid; }
        BOOL::from(found.1 == 0)
    }
    unsafe { let _ = EnumChildWindows(hwnd, Some(child), LPARAM(&raw mut found as isize)); }
    if found.1 == 0 { Err(true) } else { Ok(found.1) }
}

/// "Witcher 3" from the program file itself, if it says so.
fn description(path: &str) -> Option<String> {
    let path = HSTRING::from(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 { return None; }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, 0, size, data.as_mut_ptr().cast()).ok()?;
        let query = |key: &str| {
            let (mut value, mut len) = (std::ptr::null_mut(), 0u32);
            VerQueryValueW(data.as_ptr().cast(), &HSTRING::from(key), &mut value, &mut len).as_bool()
                .then_some((value.cast::<u16>(), len as usize)).filter(|(p, n)| !p.is_null() && *n > 0)
        };
        // the length counts bytes here
        let (lang, bytes) = query("\\VarFileInfo\\Translation")?;
        if bytes < 4 { return None; }
        let (text, len) = query(&format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", *lang, *lang.add(1)))?;
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        Some(text.trim_end_matches('\0').trim().to_string()).filter(|t| !t.is_empty())
    }
}

/// A program with a window: its file name and what it calls itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub exe: String,
    pub name: String,
    pub path: String,
}

thread_local! {
    static WINDOWS: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
}

/// Programs the user has open, by name. `usable` gives the file name to keep, or `None` to leave one out.
pub fn open_apps(usable: impl Fn(&str) -> Option<String>) -> Vec<App> {
    unsafe extern "system" fn top(hwnd: HWND, _: LPARAM) -> BOOL {
        WINDOWS.with(|w| w.borrow_mut().push(hwnd));
        true.into()
    }
    WINDOWS.with(|w| w.borrow_mut().clear());
    unsafe { let _ = EnumWindows(Some(top), LPARAM(0)); }
    let mut pids: Vec<u32> = Vec::new();
    let mut apps: Vec<App> = Vec::new();
    for hwnd in WINDOWS.with(|w| std::mem::take(&mut *w.borrow_mut())) {
        if !on_taskbar(hwnd) { continue; }
        let Ok(pid) = of_window(hwnd) else { continue };
        if pid == unsafe { GetCurrentProcessId() } || pids.contains(&pid) { continue; }
        pids.push(pid);
        let Some(path) = Process::open(pid).and_then(|p| p.path()) else { continue };
        let Some(exe) = usable(&path) else { continue };
        if apps.iter().any(|a| a.exe.eq_ignore_ascii_case(&exe)) { continue; }
        let name = description(&path).unwrap_or_else(|| crate::range_names::app_label(&exe).to_string());
        apps.push(App { exe, name, path });
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// A window the user would recognise: visible, with a title, not a tool window and not kept hidden by Windows.
fn on_taskbar(hwnd: HWND) -> bool {
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        IsWindowVisible(hwnd).as_bool() && GetWindowTextLengthW(hwnd) > 0 && ex & WS_EX_TOOLWINDOW.0 == 0 && cloaked == 0
            && GetWindow(hwnd, GW_OWNER).map_or(true, |o| o.is_invalid())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_process_is_named_and_a_finished_one_is_noticed() {
        let me = Process::open(unsafe { GetCurrentProcessId() }).unwrap();
        assert!(!me.ended());
        assert!(std::path::Path::new(&me.path().unwrap()).exists());
        let mut child = std::process::Command::new("cmd").args(["/c", "exit"]).spawn().unwrap();
        let process = Process::open(child.id());
        child.wait().unwrap();
        assert!(process.is_none_or(|p| p.ended()));
    }

    #[test]
    fn windows_programs_say_their_name() {
        let root = std::env::var("SystemRoot").unwrap();
        assert!(description(&format!("{root}\\System32\\cmd.exe")).is_some());
        assert_eq!(description("Z:\\no such file.exe"), None);
    }
}
