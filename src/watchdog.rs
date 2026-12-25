//! Crash watchdog: a second `corral.exe --watchdog` process that waits for the main process to
//! exit (normally or not) and restores the Explorer desktop list view's initial visibility. After a crash it starts
//! Corral again, and stops doing so when Corral keeps crashing.

use crate::desktop;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// How many times in a row the watchdog of this Corral started it again after a crash.
const RESTARTS: &str = "CORRAL_RESTARTS";
/// Set for a start that somebody watches (install, update): they deal with a Corral that does not come up.
pub const WATCHED_START: &str = "CORRAL_WATCHED_START";
const MOST_RESTARTS: u32 = 3;
/// A run this long was a good one: a crash after it counts as the first.
const GOOD_RUN: Duration = Duration::from_secs(600);
const WATCHED_FOR: Duration = Duration::from_secs(20);

#[derive(Debug, PartialEq, Eq)]
enum Next {
    /// Corral was closed, or whoever started it handles this.
    Nothing,
    /// Start it again as restart number `n`.
    Restart(u32),
    /// It keeps crashing: tell the user.
    GiveUp,
}

/// A Rust panic (101), or the code Windows gives a program that broke. Closing Corral, ending it in Task Manager,
/// Ctrl+C and signing out are none of these.
fn is_crash(code: u32) -> bool {
    code == 101 || (code >= 0xC000_0000 && !matches!(code, 0xC000_013A | 0xC000_0142 | 0xC000_026B | 0xFFFF_FFFF))
}

fn next(code: u32, ran: Duration, restarts: u32, watched: bool) -> Next {
    let restarts = if ran >= GOOD_RUN { 0 } else { restarts };
    if !is_crash(code) || (watched && ran < WATCHED_FOR) {
        Next::Nothing
    } else if restarts < MOST_RESTARTS {
        Next::Restart(restarts + 1)
    } else {
        Next::GiveUp
    }
}

pub struct Args {
    pub parent_pid: u32,
    pub listview: usize,
    pub explorer_pid: u32,
    pub was_visible: bool,
    /// What Corral was started with, to start it again the same way.
    pub command: Vec<String>,
}

impl Args {
    /// For the running Corral and the Explorer it sits on.
    pub fn new(listview: usize, explorer_pid: u32, was_visible: bool) -> Self {
        Self { parent_pid: std::process::id(), listview, explorer_pid, was_visible, command: std::env::args().skip(1).collect() }
    }

    pub fn to_command_line(&self) -> Vec<String> {
        let mut line = vec![
            "--watchdog".into(),
            self.parent_pid.to_string(),
            format!("{:#x}", self.listview),
            self.explorer_pid.to_string(),
            (self.was_visible as u8).to_string(),
        ];
        line.extend(self.command.iter().cloned());
        line
    }

    pub fn parse(rest: &[String]) -> Option<Self> {
        let [parent, listview, explorer, visible, command @ ..] = rest else { return None };
        Some(Self {
            parent_pid: parent.parse().ok()?,
            listview: usize::from_str_radix(listview.trim_start_matches("0x"), 16).ok()?,
            explorer_pid: explorer.parse().ok()?,
            was_visible: visible == "1",
            command: command.to_vec(),
        })
    }
}

pub fn spawn(args: &Args) -> std::io::Result<Child> {
    Command::new(std::env::current_exe()?).args(args.to_command_line()).creation_flags(CREATE_NO_WINDOW).spawn()
}

/// Body of the watchdog process. Returns the process exit code.
pub fn run(args: &Args) -> i32 {
    let started = Instant::now();
    let mut code = 0;
    unsafe {
        let Ok(parent) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, args.parent_pid) else {
            // Parent already gone: restore immediately.
            desktop::restore_listview(HWND(args.listview as *mut _), args.explorer_pid, args.was_visible);
            return 0;
        };
        WaitForSingleObject(parent, INFINITE);
        let _ = GetExitCodeProcess(parent, &mut code);
        let _ = CloseHandle(parent);
    }
    let restored = desktop::restore_listview(HWND(args.listview as *mut _), args.explorer_pid, args.was_visible);
    let restarts = std::env::var(RESTARTS).ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    match next(code, started.elapsed(), restarts, std::env::var_os(WATCHED_START).is_some()) {
        Next::Nothing => {}
        Next::Restart(n) => {
            std::thread::sleep(Duration::from_secs(1)); // Explorer may be starting again as well
            if let Ok(exe) = std::env::current_exe() {
                let _ = Command::new(exe).args(&args.command).env(RESTARTS, n.to_string()).env_remove(WATCHED_START).creation_flags(CREATE_NO_WINDOW).spawn();
            }
        }
        Next::GiveUp => give_up(&args.command),
    }
    if restored { 0 } else { 1 }
}

fn give_up(command: &[String]) {
    let options = crate::parse_options(command);
    crate::lang::init(crate::settings::load_with_backup(&options.settings_path).language);
    let light = crate::dialog::system_light();
    let mut spec = crate::dialog::DialogSpec::new(
        crate::lang::tr("Corral keeps crashing"),
        crate::lang::tr("It stopped several times in a row, so it stays closed for now. Your icons are back on the desktop, and your files and Corrals are safe."),
        crate::lang::tr("Report a problem"),
    );
    spec.secondary = Some(crate::lang::tr("Close").into());
    if crate::dialog::show(HWND::default(), light, spec).action == crate::dialog::Action::Primary {
        crate::report::run(HWND::default(), light, &options.layout_path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_roundtrip() {
        let args = Args { parent_pid: 4242, listview: 0x1011a, explorer_pid: 9932, was_visible: true, command: vec!["--desktop".into(), "--layout".into(), r"C:\a b\l.json".into()] };
        let line = args.to_command_line();
        assert_eq!(line[0], "--watchdog");
        let parsed = Args::parse(&line[1..]).unwrap();
        assert_eq!((parsed.parent_pid, parsed.listview, parsed.explorer_pid, parsed.was_visible), (4242, 0x1011a, 9932, true));
        assert_eq!(parsed.command, args.command);
        assert!(Args::parse(&line[1..3]).is_none());
        assert!(Args::parse(&line[1..5]).unwrap().command.is_empty());
    }

    #[test]
    fn only_a_crash_starts_corral_again_and_not_forever() {
        let hour = Duration::from_secs(3600);
        let quick = Duration::from_secs(5);
        for closed in [0, 1, 3, 0xC000_013A, 0x4001_0004, 0xFFFF_FFFF] {
            assert_eq!(next(closed, hour, 0, false), Next::Nothing, "{closed:#x}");
        }
        for crash in [101, 0xC000_0005, 0xC000_0409, 0xC000_00FD] {
            assert_eq!(next(crash, hour, 0, false), Next::Restart(1), "{crash:#x}");
        }
        assert_eq!(next(101, quick, 0, false), Next::Restart(1));
        assert_eq!(next(101, quick, 2, false), Next::Restart(3));
        assert_eq!(next(101, quick, 3, false), Next::GiveUp);
        assert_eq!(next(101, hour, 3, false), Next::Restart(1), "after a good run it counts from the start");
        assert_eq!(next(101, quick, 0, true), Next::Nothing, "an update puts the old version back itself");
        assert_eq!(next(101, hour, 0, true), Next::Restart(1));
    }
}
