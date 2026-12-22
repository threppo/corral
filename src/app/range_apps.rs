//! Ranges that follow apps (named-ranges-spec 5): notices listed programs coming to the front and closing.
//! The decisions are in `crate::range_apps`.

use super::{App, Drag, log, pages_glue::Cause, tick_ms};
use crate::app_process::{Process, of_window};
use crate::range_apps::Machine;
use crate::range_names::{app_name, range_of_program};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{GUI_INMENUMODE, GUI_POPUPMENUMODE, GUITHREADINFO, GetForegroundWindow, GetGUIThreadInfo};

/// How long to look for the app inside the frame of a Store app that is still starting.
const FRAME_WAIT_MS: u64 = 3000;

#[derive(Default)]
pub(super) struct State {
    machine: Machine,
    /// Processes of listed apps (their entry in lowercase). The open handle keeps the id from being reused.
    running: Vec<(String, u32, Process)>,
    /// The Range to show as soon as nothing is in the way; only the newest is kept.
    want: Option<i32>,
    /// A Store app's frame whose app was not there yet, and until when to look.
    frame: Option<(isize, u64)>,
}

impl State {
    /// The user chose a Range, or the layout was replaced.
    pub(super) fn forget(&mut self) {
        self.machine.forget();
        self.want = None;
    }

    pub(super) fn renumber(&mut self, removed: &[i32]) {
        self.machine.renumber(removed);
        self.want = self.want.filter(|n| !removed.contains(n)).map(|n| crate::pages::renumber(n, removed));
    }
}

impl App {
    fn range_apps_on(&self) -> bool {
        self.settings.swipe_enabled && !self.settings.disabled
    }

    /// `hwnd` came to the front.
    pub(super) fn range_app_front(&mut self, hwnd: HWND) {
        self.pages.apps.frame = None;
        if hwnd.0.is_null() || !self.range_apps_on() || self.layout.ranges.iter().all(|r| r.apps.is_empty()) { return; }
        match of_window(hwnd) {
            Ok(pid) => self.range_app_seen(pid),
            Err(true) => self.pages.apps.frame = Some((hwnd.0 as isize, tick_ms() + FRAME_WAIT_MS)),
            Err(false) => {}
        }
    }

    fn range_app_seen(&mut self, pid: u32) {
        if self.pages.apps.running.iter().any(|(_, p, _)| *p == pid) { return; }
        let Some(process) = Process::open(pid) else { return };
        let Some(path) = process.path() else { return };
        let Some(exe) = app_name(&path) else { return };
        // all programs of a game's folder are one app: its launcher may start the game and close
        let found = range_of_program(&self.layout.ranges, &path).filter(|(n, _)| *n < self.pages_count());
        let range = found.map(|(n, _)| n);
        let exe = found.map_or(exe.as_str(), |(_, entry)| entry).to_lowercase();
        let current = self.pages_target();
        let apps = &mut self.pages.apps;
        if range.is_none() && !apps.machine.is_running(&exe) { return; }
        apps.running.push((exe.clone(), pid, process));
        if let Some(target) = apps.machine.front(&exe, range, current) {
            log(&format!("range apps: start -> Range {target}"));
            self.pages.apps.want = Some(target);
        }
        self.range_apps_apply();
    }

    /// Runs with the slow poll that Clear view keeps anyway: a look at the few handles held, nothing without any.
    pub(super) fn range_apps_tick(&mut self) {
        let apps = &self.pages.apps;
        if apps.machine.is_idle() && apps.want.is_none() && apps.frame.is_none() { return; }
        if !self.range_apps_on() {
            self.pages.apps = State::default();
            return;
        }
        let now = tick_ms();
        if let Some((frame, until)) = self.pages.apps.frame {
            let hwnd = HWND(frame as *mut core::ffi::c_void);
            if now >= until || unsafe { GetForegroundWindow() } != hwnd {
                self.pages.apps.frame = None;
            } else if let Ok(pid) = of_window(hwnd) {
                self.pages.apps.frame = None;
                self.range_app_seen(pid);
            }
        }
        let apps = &mut self.pages.apps;
        let ended: Vec<String> = apps.running.iter().filter(|(_, _, p)| p.ended()).map(|(exe, ..)| exe.clone()).collect();
        if !ended.is_empty() {
            apps.running.retain(|(_, _, p)| !p.ended());
            for exe in ended.iter().filter(|e| !apps.running.iter().any(|(exe, ..)| exe == *e)) { apps.machine.closed(exe, now); }
        }
        if let Some(target) = apps.machine.tick(now) {
            log(&format!("range apps: closed -> Range {target}"));
            apps.want = Some(target);
        }
        self.range_apps_apply();
    }

    fn range_apps_apply(&mut self) {
        let Some(target) = self.pages.apps.want else { return };
        if self.range_apps_wait() { return; }
        self.pages.apps.want = None;
        self.page_go(target, Cause::App);
    }

    /// The user is in the middle of something on the desktop.
    fn range_apps_wait(&self) -> bool {
        if !matches!(self.drag, Drag::None) || self.ole_drag.is_some() || self.naming.is_some() || self.renaming.is_some()
            || self.note_editor_open() || self.peek.is_on() || super::range_menu::naming() { return true; }
        let mut gui = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        unsafe { GetGUIThreadInfo(GetCurrentThreadId(), &mut gui) }.is_ok() && gui.flags.0 & (GUI_INMENUMODE.0 | GUI_POPUPMENUMODE.0) != 0
    }
}
