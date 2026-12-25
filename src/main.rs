//! Corral: an independent desktop icon organizer for Windows.
#![windows_subsystem = "windows"]

mod app;
mod app_icon;
mod autostart;
mod color_state;
mod screen_picker;
mod creation;
mod desktop;
mod desktop_view;
mod dialog;
mod dpi_transition;
mod dragdrop;
mod finish;
mod gate_filter;
mod gate_host;
mod look_presets;
mod geometry;
mod glyphs;
mod group_paint;
mod home;
mod icon_metrics;
mod icon_zoom;
mod instance;
mod icon_overlay;
mod install;
mod menu_theme;
mod model;
mod motion;
#[macro_use]
mod lang;
mod desk_setup;
mod pages;
mod peek_keys;
mod persistence;
mod portal;
mod portal_menu;
mod privacy;
mod profile_store;
mod quick_hide;
mod range_names;
mod removal;
mod report;
mod range_apps;
mod app_process;
mod render;
mod round_up;
mod item_app;
mod item_facts;
mod round_up_time;
mod rollup;
mod scrollbar;
#[cfg(test)]
mod schema_compat;
mod search;
mod sections;
mod settings;
mod settings_ui;
mod sort_prompt;
mod snap;
mod soft_shadow;
mod snapshot;
mod sorting;
mod shell;
mod shell_guard;
mod shell_items_pidl;
mod shell_menu;
mod size_tip;
mod style;
mod tabs;
mod tint;
mod camouflage;
mod undo;
mod update;
mod view_state;
mod watchdog;

use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    match args.first().map(String::as_str) {
        Some("--watchdog") => {
            let code = watchdog::Args::parse(&args[1..]).map(|a| watchdog::run(&a)).unwrap_or(2);
            std::process::exit(code);
        }
        Some("--settings") => {
            // Settings window only (no desktop hosting). `--settings-path <file>` overrides the store.
            let path = args
                .iter()
                .position(|a| a == "--settings-path")
                .and_then(|i| args.get(i + 1))
                .map(std::path::PathBuf::from)
                .unwrap_or_else(settings::default_path);
            // `--layout <file>` names the layout the Rules page lists Corrals from (read-only);
            // `--page <name>` opens a page directly (QA).
            let layout = args
                .iter()
                .position(|a| a == "--layout")
                .and_then(|i| args.get(i + 1))
                .map(std::path::PathBuf::from)
                .unwrap_or_else(default_layout_path);
            let page = args.iter().position(|a| a == "--page").and_then(|i| args.get(i + 1)).and_then(|n| settings_ui::Page::from_name(n));
            open_settings(&path, &layout, page);
        }
        // Windows' list of apps starts this one.
        Some("--install" | "--uninstall") if { lang::init(settings::load_with_backup(&settings::default_path()).language); false } => {}
        Some("--uninstall") if args.iter().any(|a| a == "--quiet") => finish(removal::run_quiet()),
        // Package managers start this one.
        Some("--install") => finish(install::run()),
        Some("--uninstall") => {
            removal::run(windows::Win32::Foundation::HWND::default(), dialog::system_light(), &default_layout_path(), &settings::default_path());
        }
        Some("--probe") => probe(),
        Some("--probe-view") => probe_view(),
        // QA: the "Turn off sorting?" prompt alone (`--isdesktop` variant); prints the answer, changes nothing.
        Some("--qa-sort-prompt") => {
            let answer = sort_prompt::ask(args.iter().any(|a| a == "--isdesktop"));
            println!("{answer:?}");
        }
        _ => {
            let options = parse_options(&args);
            // A preview on the real layout beside another Corral: two processes would save one file. Previews on
            // their own layout files stay free to run.
            let _preview_lock = if options.mode == app::Mode::Preview && options.layout_path == default_layout_path() {
                // a portable Corral shares no files with one that runs from another place
                let shared = !home::is_portable() || std::env::current_exe().is_ok_and(|exe| instance::is_running(&exe));
                let desktop_running = shared && matches!(desktop::take_desktop_lock(), desktop::LockOutcome::Taken);
                let preview = desktop::take_preview_lock();
                match preview_start(desktop_running, shared && matches!(preview, desktop::LockOutcome::Taken)) {
                    PreviewStart::OpenSettings => open_settings(&options.settings_path, &options.layout_path, None),
                    PreviewStart::RaisePreview => {
                        desktop::raise_preview();
                        std::process::exit(0);
                    }
                    PreviewStart::Run => Some(preview),
                }
            } else {
                None
            };
            // One Corral on a desktop: two would act on one layout and settings file. The lock lives until the
            // process ends.
            let _desktop_lock = if options.mode == app::Mode::Desktop {
                match desktop::take_desktop_lock() {
                    desktop::LockOutcome::Held(lock) => Some(lock),
                    desktop::LockOutcome::Taken => {
                        app::log("corral: another Corral already runs on this desktop, not starting");
                        eprintln!("corral: another Corral already runs on this desktop");
                        std::process::exit(EXIT_ALREADY_RUNNING);
                    }
                    // Better a second Corral than no Corral: this is only a guard.
                    desktop::LockOutcome::Unavailable => None,
                }
            } else {
                None
            };
            if options.mode == app::Mode::Desktop && args.iter().any(|a| a == "--autostart") {
                autostart::start_logs();
            }
            if options.mode == app::Mode::Desktop && options.layout_path == default_layout_path() {
                removal::list_in_windows();
            }
            std::process::exit(app::run(options));
        }
    }
}

/// End a command nobody watches: 0, or 1 with the reason on stderr.
fn finish(result: Result<(), String>) -> ! {
    if let Err(why) = &result {
        eprintln!("corral: {why}");
    }
    std::process::exit(result.is_err() as i32);
}

/// `--desktop` while another Corral runs on this desktop: nothing was touched.
const EXIT_ALREADY_RUNNING: i32 = 3;

/// The Settings window alone, without desktop hosting.
fn open_settings(path: &std::path::Path, layout: &std::path::Path, page: Option<settings_ui::Page>) -> ! {
    // Started again while one is open (two quick menu clicks, a shortcut): that one comes forward.
    // `--page` and a colour target ask for a particular view, so they keep their own window.
    if page.is_none() && std::env::var_os("CORRAL_SETTINGS_COLOR_TARGET").is_none()
        && settings::style_request::send_raise(layout) == settings::style_request::LiveOutcome::Applied {
        std::process::exit(0);
    }
    tint::use_for_settings_only();
    std::process::exit(settings_ui::run_settings_window(path, layout, page));
}

#[derive(Debug, PartialEq, Eq)]
enum PreviewStart {
    Run,
    OpenSettings,
    RaisePreview,
}

/// A second start on the real layout. If Windows gives no answer about a lock, it counts as free.
fn preview_start(desktop_running: bool, preview_running: bool) -> PreviewStart {
    if desktop_running {
        PreviewStart::OpenSettings
    } else if preview_running {
        PreviewStart::RaisePreview
    } else {
        PreviewStart::Run
    }
}

#[cfg(test)]
mod start_tests {
    use super::*;

    #[test]
    fn a_start_beside_another_corral_never_runs_a_second_preview() {
        assert_eq!(preview_start(false, false), PreviewStart::Run);
        assert_eq!(preview_start(true, false), PreviewStart::OpenSettings);
        assert_eq!(preview_start(false, true), PreviewStart::RaisePreview);
        assert_eq!(preview_start(true, true), PreviewStart::OpenSettings, "the desktop Corral comes first");
    }

    #[test]
    fn only_the_real_layout_counts_as_shared() {
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_options(&args(&[])).layout_path, default_layout_path());
        assert_eq!(parse_options(&args(&["--preview"])).layout_path, default_layout_path());
        assert_ne!(parse_options(&args(&["--layout", "throwaway.json"])).layout_path, default_layout_path());
    }
}

/// Read-only diagnostics: desktop host and monitors. Changes nothing.
fn probe() {
    match desktop::find_host() {
        Some(host) => println!("host: {}", desktop::describe(&host)),
        None => println!("host: not found"),
    }
    for monitor in desktop::monitors() {
        println!("monitor: {} bounds={:?} work={:?} dpi={}", monitor.name, monitor.bounds, monitor.work, monitor.dpi);
    }
}

/// `corral [--desktop | --preview] [--layout PATH] [--seconds N]`
/// Default is `--preview` until desktop mode has passed its gating tests.
pub(crate) fn parse_options(args: &[String]) -> app::Options {
    let mut options = app::Options {
        mode: app::Mode::Preview,
        layout_path: default_layout_path(),
        seconds: None,
        settings_path: settings::default_path(),
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--desktop" => options.mode = app::Mode::Desktop,
            "--preview" => options.mode = app::Mode::Preview,
            "--layout" => {
                if let Some(path) = iter.next() {
                    options.layout_path = std::path::PathBuf::from(path);
                }
            }
            "--seconds" => options.seconds = iter.next().and_then(|s| s.parse().ok()),
            "--settings-path" => {
                if let Some(path) = iter.next() {
                    options.settings_path = std::path::PathBuf::from(path);
                }
            }
            _ => {}
        }
    }
    options
}

pub(crate) fn default_layout_path() -> std::path::PathBuf {
    home::folder().join("layout.json")
}

/// Read-only: Explorer's current desktop icon positions and view metrics.
fn probe_view() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    match desktop_view::read_desktop_view() {
        Ok(v) => {
            println!("icon_size={} spacing={:?} view_mode={} auto_arrange={} align_to_grid={}", v.icon_size, v.spacing, v.view_mode, v.auto_arrange, v.align_to_grid);
            for icon in v.icons {
                println!("{:?} {}", icon.position, icon.parsing_name);
            }
        }
        Err(e) => println!("desktop view unavailable: {e}"),
    }
}

