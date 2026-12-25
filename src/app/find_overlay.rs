//! Global "Find anything" D2D overlay: searches across every Corral, Folder Gate (all Ranges and
//! tabs), and loose desktop icon. Opens on `Ctrl+Shift+F`, `Ctrl+F` on the desktop surface, typing
//! during Glance, or the tray menu's "Find anything...".
//!
//! Pure layered Direct2D window (`CorralFind`, `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED`),
//! read-only over `App::items` and `App::layout` — never moves or deletes files.

use super::group_search::read_clipboard_text;
use super::selection::ItemKey;
use super::{App, log, lparam_point};
use crate::geometry::{Rect, to_px};
use crate::model::{GroupContent, RollState};
use crate::render::{Align, Ctx, RectF, Rgba, Surface, TextStyle, measure_text, present_layered};
use crate::search::{self, Candidate, Match};
use crate::shell;
use crate::style;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_BACK, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LMENU, VK_NEXT, VK_PRIOR,
    VK_RETURN, VK_RMENU, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

/// Posted to `App::message_window` when background recents statting finishes.
pub(super) const WM_RECENTS_READY: u32 = WM_APP + 0x179;

struct RecentsJob {
    id: u64,
    notify: isize,
    paths: Vec<String>,
}

static NEXT_RECENTS_JOB: AtomicU64 = AtomicU64::new(1);

fn recents_ready_slot() -> &'static Mutex<Option<(u64, Vec<Option<u64>>)>> {
    static SLOT: OnceLock<Mutex<Option<(u64, Vec<Option<u64>>)>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn recents_worker() -> &'static mpsc::Sender<RecentsJob> {
    static TX: OnceLock<mpsc::Sender<RecentsJob>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<RecentsJob>();
        std::thread::Builder::new()
            .name("corral-find-recents".into())
            .spawn(move || {
                while let Ok(mut job) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        job = newer;
                    }
                    let times = collect_modified_times_paths(&job.paths);
                    if let Ok(mut slot) = recents_ready_slot().lock() {
                        *slot = Some((job.id, times));
                    }
                    if job.notify != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                HWND(job.notify as *mut _),
                                WM_RECENTS_READY,
                                WPARAM(0),
                                LPARAM(job.id as isize),
                            );
                        }
                    }
                }
            })
            .expect("find-recents worker");
        tx
    })
}

fn collect_modified_times_paths(paths: &[String]) -> Vec<Option<u64>> {
    let mut stat_budget = MAX_RECENT_STAT_ITEMS;
    paths
        .iter()
        .map(|p| {
            if stat_budget == 0
                || !super::quick_look::is_safe_local_path(p)
                || super::quick_look::is_cloud_placeholder(p)
            {
                return None;
            }
            stat_budget -= 1;
            std::fs::metadata(p)
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
        })
        .collect()
}

/// Rows on screen; the list scrolls through the rest.
const MAX_RESULTS: usize = 8;
/// Best matches kept to scroll through.
const MAX_MATCHES: usize = 200;
const MAX_QUERY_CHARS: usize = 128;
const MAX_RECENT_STAT_ITEMS: usize = 400;
const WIDTH_DIP: i32 = 540;
const INPUT_H_DIP: i32 = 46;
const ROW_H_DIP: i32 = 38;
const FOOTER_H_DIP: i32 = 28;
const PAD_DIP: i32 = 8;

/// Built-in keyboard commands reachable by typing `>` in Find Anything.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PaletteAction {
    ToggleClearView,
    TogglePrivacy,
    FoldAll,
    UnfoldAll,
    ToggleCamouflage,
    SetCamouflageStyle(crate::camouflage::BlendStyle),
    RunRoundUp,
    SaveBackup,
    UndoLayout,
    RedoLayout,
    SwitchRange(i32),
    NewNoteCorral,
    ToggleItemCounts,
    ApplyPreset(crate::look_presets::LookPreset),
    RevertLookPreset,
    OpenSettings,
}

#[derive(Clone, Debug)]
struct CommandEntry {
    title: String,
    category: &'static str,
    glyph: &'static str,
    keywords: &'static str,
    action: PaletteAction,
}

enum RowView<'a> {
    Item {
        candidate: &'a Candidate,
        icon: Option<&'a crate::shell::IconBitmap>,
        age: Option<String>,
    },
    Command(&'a CommandEntry),
}

/// Live state of the floating Find Anything window (`None` while closed).
pub(super) struct FindOverlay {
    pub hwnd: HWND,
    surface: Surface,
    origin: (i32, i32),
    dpi: u32,
    query: String,
    high_surrogate: Option<u16>,
    candidates: Vec<Candidate>,
    modified_secs: Vec<Option<u64>>,
    recents_job_id: u64,
    now_secs: u64,
    commands: Vec<CommandEntry>,
    matches: Vec<Match>,
    command_matches: Vec<usize>,
    /// Index in the matches; `first` is the match on the top row, `hovered` a row.
    selected: usize,
    first: usize,
    hovered: Option<usize>,
    /// Ctrl+A: the next key replaces the text.
    all_selected: bool,
}

/// The top row that keeps `selected` on screen.
fn scroll_to(selected: usize, first: usize, count: usize) -> usize {
    let last_top = count.saturating_sub(MAX_RESULTS);
    first.clamp((selected + 1).saturating_sub(MAX_RESULTS), selected).min(last_top)
}

fn is_command_query(query: &str) -> bool {
    query.trim_start().starts_with('>')
}

fn command_filter_text(query: &str) -> &str {
    query.trim_start().strip_prefix('>').unwrap_or("").trim()
}

fn format_relative_age(modified: u64, now: u64) -> String {
    let delta = now.saturating_sub(modified);
    if delta < 90 {
        crate::lang::tr("Just now").to_string()
    } else if delta < 3600 {
        crate::trf!("{}m ago", delta / 60)
    } else if delta < 86_400 {
        crate::trf!("{}h ago", delta / 3600)
    } else if delta < 86_400 * 30 {
        crate::trf!("{}d ago", delta / 86_400)
    } else {
        crate::trf!("{}mo ago", (delta / (86_400 * 30)).max(1))
    }
}

fn rank_commands(query: &str, commands: &[CommandEntry], limit: usize) -> Vec<usize> {
    let filter = command_filter_text(query);
    if filter.is_empty() {
        return (0..commands.len().min(limit)).collect();
    }
    let mut scored: Vec<(u32, usize)> = commands
        .iter()
        .enumerate()
        .filter_map(|(i, cmd)| {
            let best = search::score_item(filter, &cmd.title, cmd.keywords, Some(cmd.category))?;
            Some((best, i))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().take(limit).map(|(_, i)| i).collect()
}

fn rank_items_or_recent(
    query: &str,
    candidates: &[Candidate],
    modified_secs: &[Option<u64>],
    limit: usize,
) -> Vec<Match> {
    if !query.trim().is_empty() {
        return search::rank(query, candidates, limit);
    }
    let mut dated: Vec<(u64, usize)> = modified_secs
        .iter()
        .enumerate()
        .filter_map(|(i, m)| (*m).map(|ts| (ts, i)))
        .collect();
    if dated.is_empty() {
        return search::rank("", candidates, limit);
    }
    dated.sort_by(|a, b| {
        b.0.cmp(&a.0).then_with(|| {
            candidates[a.1]
                .display_name
                .to_lowercase()
                .cmp(&candidates[b.1].display_name.to_lowercase())
        })
    });
    dated
        .into_iter()
        .take(limit)
        .map(|(_, index)| Match { index, score: 0 })
        .collect()
}

/// Pure geometry of the overlay window in window-client physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OverlayLayout {
    width: i32,
    height: i32,
    input: Rect,
    list_top: i32,
    row_h: i32,
    row_count: usize,
    footer: Rect,
}

fn compute_layout(dpi: u32, row_count: usize) -> OverlayLayout {
    let px = |d| to_px(d, dpi);
    let width = px(WIDTH_DIP);
    let pad = px(PAD_DIP);
    let input_h = px(INPUT_H_DIP);
    let row_h = px(ROW_H_DIP);
    let footer_h = px(FOOTER_H_DIP);
    let visible_rows = row_count.min(MAX_RESULTS);
    let list_h = if visible_rows == 0 {
        row_h
    } else {
        visible_rows as i32 * row_h
    };
    let input = Rect::new(pad, pad, width - pad, pad + input_h);
    let list_top = input.bottom + px(4);
    let footer_top = list_top + list_h + px(4);
    let height = footer_top + footer_h;
    let footer = Rect::new(pad, footer_top, width - pad, height);
    OverlayLayout { width, height, input, list_top, row_h, row_count: visible_rows, footer }
}

fn row_rect(lay: &OverlayLayout, dpi: u32, index: usize) -> Rect {
    let pad = to_px(PAD_DIP, dpi);
    let top = lay.list_top + index as i32 * lay.row_h;
    Rect::new(pad, top + to_px(1, dpi), lay.width - pad, top + lay.row_h - to_px(1, dpi))
}

fn hit_row(lay: &OverlayLayout, dpi: u32, point: (i32, i32)) -> Option<usize> {
    if lay.row_count == 0 {
        return None;
    }
    (0..lay.row_count).find(|&i| row_rect(lay, dpi, i).contains(point.0, point.1))
}

/// Center horizontally and sit near the upper fifth of `work`, clamped inside `work`.
fn place_on_monitor(work: Rect, size: (i32, i32)) -> (i32, i32) {
    let x = work.left + (work.width() - size.0) / 2;
    let y = work.top + (work.height() / 5).min((work.height() - size.1).max(0));
    (
        x.clamp(work.left, (work.right - size.0).max(work.left)),
        y.clamp(work.top, (work.bottom - size.1).max(work.top)),
    )
}

impl App {
    pub(super) fn find_overlay_open(&self) -> bool {
        self.find_overlay.is_some()
    }

    pub(super) fn find_overlay_owns(&self, hwnd: HWND) -> bool {
        self.find_overlay.as_ref().is_some_and(|f| f.hwnd == hwnd)
    }

    /// " · Gaming" after a place on another Range than the first; the first is mentioned only by its name.
    fn range_suffix(&self, range: i32) -> String {
        if self.settings.swipe_enabled && (range > 0 || self.layout.range_name(range).is_some()) {
            format!(" · {}", self.layout.range_label(range))
        } else {
            String::new()
        }
    }

    /// Collect every searchable item across all Corrals, Folder Gates, and loose desktop items.
    fn collect_search_candidates(&self) -> Vec<Candidate> {
        let mut out = Vec::new();
        if self.settings.privacy_mode { return out; } // commands only
        let mut seen_desktop: std::collections::HashSet<String> = std::collections::HashSet::new();

        // 1. Corrals and Folder Gates (all Ranges and inactive tabs included).
        for group in &self.layout.groups {
            let range = if group.all_pages || !self.settings.swipe_enabled { 0 } else { group.swipe_index };
            let range_suffix = if group.all_pages { String::new() } else { self.range_suffix(range) };
            match &group.content {
                GroupContent::Items { items } => {
                    let title = if group.title.is_empty() { "Corral" } else { group.title.as_str() };
                    let location = format!("{title}{range_suffix}");
                    for name in items {
                        if let Some(item) = self.items.iter().find(|i| i.gate.is_none() && i.shell.parsing_name.eq_ignore_ascii_case(name)) {
                            seen_desktop.insert(item.shell.parsing_name.to_lowercase());
                            out.push(Candidate {
                                display_name: item.shell.display_name.clone(),
                                parsing_name: item.shell.parsing_name.clone(),
                                location: location.clone(),
                                group_id: Some(group.id),
                                gate_id: None,
                                range,
                                is_folder: item.shell.is_folder && !item.shell.is_link,
                            });
                        }
                    }
                }
                GroupContent::Portal { .. } => {
                    let title = self.portal_title(group);
                    let title = if title.is_empty() { crate::lang::tr("Gate") } else { title.as_str() };
                    let location = crate::trf!("{} · Gate{}", title, range_suffix);
                    for item in self.items.iter().filter(|i| i.gate == Some(group.id)) {
                        out.push(Candidate {
                            display_name: item.shell.display_name.clone(),
                            parsing_name: item.shell.parsing_name.clone(),
                            location: location.clone(),
                            group_id: Some(group.id),
                            gate_id: Some(group.id),
                            range,
                            is_folder: item.shell.is_folder && !item.shell.is_link,
                        });
                    }
                }
                GroupContent::Notes { text } => {
                    let title = if group.title.is_empty() { crate::lang::tr("Notes") } else { group.title.as_str() };
                    let snippet = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
                    let display = if snippet.is_empty() {
                        title.to_string()
                    } else {
                        format!("{title}: {}", snippet.trim())
                    };
                    out.push(Candidate {
                        display_name: display,
                        parsing_name: format!("::note:{}", group.id),
                        location: format!("{}{range_suffix}", crate::lang::tr("Note")),
                        group_id: Some(group.id),
                        gate_id: None,
                        range,
                        is_folder: false,
                    });
                }
            }
        }

        // 2. Loose desktop items not owned by any Corral.
        for item in self.items.iter().filter(|i| i.gate.is_none()) {
            if seen_desktop.contains(&item.shell.parsing_name.to_lowercase()) {
                continue;
            }
            let range = if self.settings.swipe_enabled { self.layout.icon_page(&item.shell.parsing_name) } else { 0 };
            let location = format!("{}{}", crate::lang::tr("Desktop"), self.range_suffix(range));
            out.push(Candidate {
                display_name: item.shell.display_name.clone(),
                parsing_name: item.shell.parsing_name.clone(),
                location,
                group_id: None,
                gate_id: None,
                range,
                is_folder: item.shell.is_folder && !item.shell.is_link,
            });
        }
        out
    }

    fn collect_commands(&self) -> Vec<CommandEntry> {
        let mut cmds = vec![
            CommandEntry {
                title: if self.qh.is_hidden() { crate::lang::tr("Show desktop (exit Clear view)").into() } else { crate::lang::tr("Clear view (hide desktop icons)").into() },
                category: crate::lang::tr("View"),
                glyph: "\u{ED1A}",
                keywords: "clear view hide desktop toggle",
                action: PaletteAction::ToggleClearView,
            },
            CommandEntry {
                title: if self.settings.privacy_mode { crate::lang::tr("Turn Privacy mode off").into() } else { crate::lang::tr("Turn Privacy mode on (hide names and icons)").into() },
                category: crate::lang::tr("View"),
                glyph: "\u{E72E}",
                keywords: "privacy hide names icons mask share screen presentation toggle",
                action: PaletteAction::TogglePrivacy,
            },
        ];
        if self.settings.rollup_enabled {
            cmds.push(CommandEntry {
                title: crate::lang::tr("Fold all Corrals").into(),
                category: crate::lang::tr("Layout"),
                glyph: "\u{E70E}",
                keywords: "fold collapse minimize",
                action: PaletteAction::FoldAll,
            });
        }
        cmds.extend([
            CommandEntry {
                title: crate::lang::tr("Unfold all Corrals").into(),
                category: crate::lang::tr("Layout"),
                glyph: "\u{E70D}",
                keywords: "expand unroll open all",
                action: PaletteAction::UnfoldAll,
            },
            CommandEntry {
                title: if self.settings.desktop_blend_icons { crate::lang::tr("Turn Camouflage off").into() } else { crate::lang::tr("Turn Camouflage on").into() },
                category: crate::lang::tr("Camouflage"),
                glyph: "\u{E790}",
                keywords: "blend wallpaper icons toggle",
                action: PaletteAction::ToggleCamouflage,
            },
            CommandEntry {
                title: crate::lang::tr("Camouflage: Adaptive glass").into(),
                category: crate::lang::tr("Camouflage"),
                glyph: "\u{E790}",
                keywords: "style blend adaptive glass",
                action: PaletteAction::SetCamouflageStyle(crate::camouflage::BlendStyle::AdaptiveGlass),
            },
            CommandEntry {
                title: crate::lang::tr("Camouflage: Quiet fade").into(),
                category: crate::lang::tr("Camouflage"),
                glyph: "\u{E790}",
                keywords: "style blend quiet fade minimal",
                action: PaletteAction::SetCamouflageStyle(crate::camouflage::BlendStyle::QuietFade),
            },
            CommandEntry {
                title: crate::lang::tr("Run Round-up now").into(),
                category: crate::lang::tr("Organize"),
                glyph: "\u{E8CB}",
                keywords: "sort auto organize apply",
                action: PaletteAction::RunRoundUp,
            },
            CommandEntry {
                title: crate::lang::tr("Save layout backup").into(),
                category: crate::lang::tr("Backup"),
                glyph: "\u{E74E}",
                keywords: "backup save restore",
                action: PaletteAction::SaveBackup,
            },
            CommandEntry {
                title: crate::lang::tr("New Note Corral").into(),
                category: crate::lang::tr("Create"),
                glyph: "\u{E70B}",
                keywords: "sticky note checklist todo create",
                action: PaletteAction::NewNoteCorral,
            },
            CommandEntry {
                title: if self.settings.show_item_counts { crate::lang::tr("Hide titlebar item counts").into() } else { crate::lang::tr("Show titlebar item counts").into() },
                category: crate::lang::tr("View"),
                glyph: "\u{E8FD}",
                keywords: "count badge titlebar number items",
                action: PaletteAction::ToggleItemCounts,
            },
            CommandEntry {
                title: crate::lang::tr("Open Corral Settings").into(),
                category: crate::lang::tr("App"),
                glyph: "\u{E713}",
                keywords: "preferences configure options",
                action: PaletteAction::OpenSettings,
            },
        ]);
        if self.undo.can_undo() {
            cmds.push(CommandEntry {
                title: crate::lang::tr("Undo last layout change").into(),
                category: "Ctrl+Z",
                glyph: "\u{E7A7}",
                keywords: "undo revert layout",
                action: PaletteAction::UndoLayout,
            });
        }
        if self.undo.can_redo() {
            cmds.push(CommandEntry {
                title: crate::lang::tr("Redo layout change").into(),
                category: "Ctrl+Y",
                glyph: "\u{E7A6}",
                keywords: "redo layout",
                action: PaletteAction::RedoLayout,
            });
        }
        for preset in crate::look_presets::LookPreset::ALL {
            cmds.push(CommandEntry {
                title: crate::trf!("Look preset: {}", preset.label()),
                category: crate::lang::tr("Preset"),
                glyph: "\u{E790}",
                keywords: preset.description(),
                action: PaletteAction::ApplyPreset(preset),
            });
        }
        if self.previous_look_settings.is_some() {
            cmds.push(CommandEntry {
                title: crate::lang::tr("Revert last Look preset").into(),
                category: crate::lang::tr("Preset"),
                glyph: "\u{E7A7}",
                keywords: "undo restore previous look preset theme",
                action: PaletteAction::RevertLookPreset,
            });
        }
        if self.settings.swipe_enabled {
            for r in (0..self.pages_count()).filter(|r| *r != self.pages.current) {
                cmds.push(CommandEntry {
                    title: crate::trf!("Switch to {}", self.layout.range_label(r)),
                    category: crate::lang::tr("Range"),
                    glyph: "\u{E809}",
                    keywords: "page workspace desktop range",
                    action: PaletteAction::SwitchRange(r),
                });
            }
        }
        cmds
    }

    fn queue_recents_stat(&self, candidates: &[Candidate]) -> u64 {
        let id = NEXT_RECENTS_JOB.fetch_add(1, Ordering::Relaxed);
        let paths: Vec<String> = candidates.iter().map(|c| c.parsing_name.clone()).collect();
        let _ = recents_worker().send(RecentsJob {
            id,
            notify: self.message_window.0 as isize,
            paths,
        });
        id
    }

    pub(super) fn apply_find_recents_ready(&mut self) {
        let ready = recents_ready_slot().lock().ok().and_then(|mut s| s.take());
        let Some((job_id, times)) = ready else { return };
        let rerender = if let Some(overlay) = self.find_overlay.as_mut() {
            if overlay.recents_job_id != job_id || times.len() != overlay.candidates.len() {
                return;
            }
            overlay.modified_secs = times;
            if overlay.query.trim().is_empty() {
                Self::refresh_find_matches(overlay);
                true
            } else {
                false
            }
        } else {
            false
        };
        if rerender {
            self.render_find_overlay();
        }
    }

    /// Icons of Gate items that were still being fetched when their rows were painted.
    pub(super) fn refresh_find_icons(&mut self) {
        if self.find_overlay.as_ref().is_some_and(|o| !is_command_query(&o.query)) { self.render_find_overlay(); }
    }

    fn refresh_find_matches(overlay: &mut FindOverlay) {
        if is_command_query(&overlay.query) {
            overlay.command_matches = rank_commands(&overlay.query, &overlay.commands, MAX_MATCHES);
            overlay.matches.clear();
        } else {
            overlay.command_matches.clear();
            overlay.matches = rank_items_or_recent(
                &overlay.query,
                &overlay.candidates,
                &overlay.modified_secs,
                MAX_MATCHES,
            );
        }
        overlay.selected = 0;
        overlay.first = 0;
        overlay.hovered = None;
    }

    /// Open (or refocus) the global Find Anything overlay, optionally seeding `initial` text.
    pub(super) fn open_find_overlay(&mut self, initial: Option<&str>) {
        self.type_ahead.clear();
        self.close_quick_look();
        // nothing to list by name: start with the commands
        let initial = initial.or(self.settings.privacy_mode.then_some(">"));
        let candidates = self.collect_search_candidates();
        let modified_secs = vec![None; candidates.len()];
        let recents_job_id = self.queue_recents_stat(&candidates);
        let commands = self.collect_commands();
        let now_secs = crate::gate_filter::now_unix_secs().max(0) as u64;
        if let Some(overlay) = &mut self.find_overlay {
            overlay.candidates = candidates;
            overlay.modified_secs = modified_secs;
            overlay.recents_job_id = recents_job_id;
            overlay.commands = commands;
            overlay.now_secs = now_secs;
            if let Some(text) = initial {
                for ch in text.chars().filter(|c| !c.is_control()) {
                    if overlay.query.chars().count() < MAX_QUERY_CHARS {
                        overlay.query.push(ch);
                    }
                }
            }
            Self::refresh_find_matches(overlay);
            let hwnd = overlay.hwnd;
            self.render_find_overlay();
            unsafe {
                let _ = SetForegroundWindow(hwnd);
                let _ = SetFocus(hwnd);
            }
            return;
        }

        let monitor = {
            let mut cursor = POINT::default();
            let under = unsafe { GetCursorPos(&mut cursor) }
                .ok()
                .and_then(|_| self.monitors.iter().find(|m| m.bounds.contains(cursor.x, cursor.y)));
            under.or_else(|| self.monitors.first()).cloned()
        };
        let dpi = monitor.as_ref().map_or(self.dpi(), |m| m.dpi);
        let work = monitor.as_ref().map_or(Rect::new(0, 0, 1280, 760), |m| m.work);

        let query = initial
            .map(|s| s.chars().filter(|c| !c.is_control()).take(MAX_QUERY_CHARS).collect::<String>())
            .unwrap_or_default();
        let (matches, command_matches) = if is_command_query(&query) {
            (Vec::new(), rank_commands(&query, &commands, MAX_RESULTS))
        } else {
            (rank_items_or_recent(&query, &candidates, &modified_secs, MAX_RESULTS), Vec::new())
        };
        let visible_rows = if is_command_query(&query) { command_matches.len() } else { matches.len() };
        let lay = compute_layout(dpi, visible_rows);
        let origin = place_on_monitor(work, (lay.width, lay.height));

        let Ok(surface) = Surface::new(lay.width.max(1) as u32, lay.height.max(1) as u32) else {
            return;
        };
        // In preview mode stay owned by the preview host; in desktop mode stay unowned so
        // activating the topmost palette never pulls the desktop surface up through its owner chain.
        let owner = self.preview_host.unwrap_or_default();
        let hwnd = match unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                w!("CorralFind"),
                &crate::lang::w("Find anything"),
                WS_POPUP | WS_VISIBLE,
                origin.0,
                origin.1,
                lay.width,
                lay.height,
                owner,
                HMENU::default(),
                self.instance,
                None,
            )
        } {
            Ok(h) => h,
            Err(e) => {
                log(&format!("find overlay: create failed: {e}"));
                return;
            }
        };

        self.find_overlay = Some(FindOverlay {
            hwnd,
            surface,
            origin,
            dpi,
            query,
            high_surrogate: None,
            candidates,
            modified_secs,
            recents_job_id,
            now_secs,
            commands,
            matches,
            command_matches,
            selected: 0,
            first: 0,
            all_selected: false,
            hovered: None,
        });
        self.render_find_overlay();
        unsafe {
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, origin.0, origin.1, lay.width, lay.height, SWP_SHOWWINDOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(hwnd);
        }
    }

    pub(super) fn close_find_overlay(&mut self) {
        let Some(overlay) = self.find_overlay.take() else { return };
        unsafe {
            let _ = DestroyWindow(overlay.hwnd);
        }
    }

    fn visible_find_count(overlay: &FindOverlay) -> usize {
        if is_command_query(&overlay.query) {
            overlay.command_matches.len()
        } else {
            overlay.matches.len()
        }
    }

    fn render_find_overlay(&mut self) {
        let private = self.settings.privacy_mode;
        let Some(overlay) = self.find_overlay.as_mut() else { return };
        let cmd_mode = is_command_query(&overlay.query);
        let row_count = Self::visible_find_count(overlay);
        let lay = compute_layout(overlay.dpi, row_count);
        let _ = overlay.surface.resize(lay.width.max(1) as u32, lay.height.max(1) as u32);

        let Some(overlay) = self.find_overlay.as_ref() else { return };
        // Snapshot icons for the currently visible item rows so drawing doesn't borrow `self`.
        let row_icons: Vec<Option<crate::shell::IconBitmap>> = if cmd_mode {
            Vec::new()
        } else {
            overlay
                .matches
                .iter()
                .skip(overlay.first)
                .take(MAX_RESULTS)
                .map(|m| {
                    let c = &overlay.candidates[m.index];
                    self.items
                        .iter()
                        .find(|i| i.gate == c.gate_id && i.shell.parsing_name.eq_ignore_ascii_case(&c.parsing_name))
                        .and_then(|i| self.card_icon(i))
                })
                .collect()
        };

        let overlay = self.find_overlay.as_mut().unwrap();
        let dpi = overlay.dpi;
        let query = overlay.query.clone();
        let selected = overlay.selected.wrapping_sub(overlay.first);
        let hovered = overlay.hovered;
        let place = ListPlace { first: overlay.first, matches: row_count, all_selected: overlay.all_selected };
        let total = if cmd_mode { overlay.commands.len() } else { overlay.candidates.len() };
        let showing_recent = !cmd_mode && query.trim().is_empty() && overlay.modified_secs.iter().any(Option::is_some);
        let rows: Vec<RowView<'_>> = if cmd_mode {
            overlay
                .command_matches
                .iter()
                .skip(overlay.first)
                .take(MAX_RESULTS)
                .map(|&idx| RowView::Command(&overlay.commands[idx]))
                .collect()
        } else {
            overlay
                .matches
                .iter()
                .skip(overlay.first)
                .take(MAX_RESULTS)
                .enumerate()
                .map(|(i, m)| RowView::Item {
                    candidate: &overlay.candidates[m.index],
                    icon: row_icons[i].as_ref(),
                    age: showing_recent
                        .then(|| overlay.modified_secs[m.index].map(|ts| format_relative_age(ts, overlay.now_secs)))
                        .flatten(),
                })
                .collect()
        };

        let drawn = overlay.surface.draw(|ctx| {
            draw_overlay(ctx, &lay, dpi, &query, &rows, selected, hovered, total, cmd_mode, showing_recent, private, place)
        });
        if drawn.is_ok() {
            let _ = present_layered(overlay.hwnd, &overlay.surface, overlay.origin, 255);
            unsafe {
                let _ = SetWindowPos(
                    overlay.hwnd,
                    HWND_TOPMOST,
                    overlay.origin.0,
                    overlay.origin.1,
                    lay.width,
                    lay.height,
                    SWP_NOACTIVATE,
                );
            }
        }
    }

    /// Window messages delivered to the `CorralFind` overlay window.
    pub(super) fn handle_find_overlay(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_ACTIVATE if (wparam.0 & 0xffff) == 0 /* WA_INACTIVE */ => {
                self.close_find_overlay();
                Some(LRESULT(0))
            }
            WM_KILLFOCUS => {
                self.close_find_overlay();
                Some(LRESULT(0))
            }
            WM_CHAR => {
                let (ctrl, lalt, ralt) = unsafe {
                    (
                        GetKeyState(VK_CONTROL.0 as i32) < 0,
                        GetKeyState(VK_LMENU.0 as i32) < 0,
                        GetKeyState(VK_RMENU.0 as i32) < 0,
                    )
                };
                let unit = wparam.0 as u16;
                if !super::type_ahead::is_text_char(unit, ctrl, lalt, ralt) {
                    return Some(LRESULT(0));
                }
                let changed = if let Some(overlay) = self.find_overlay.as_mut() {
                    let high = overlay.high_surrogate.take();
                    let ch = if (0xD800..=0xDBFF).contains(&unit) {
                        overlay.high_surrogate = Some(unit);
                        None
                    } else if (0xDC00..=0xDFFF).contains(&unit) {
                        high.and_then(|h| char::decode_utf16([h, unit]).next()).and_then(Result::ok)
                    } else {
                        char::from_u32(u32::from(unit))
                    };
                    if let Some(ch) = ch.filter(|c| !c.is_control()) {
                        if std::mem::take(&mut overlay.all_selected) { overlay.query.clear(); }
                        if overlay.query.chars().count() < MAX_QUERY_CHARS {
                            overlay.query.push(ch);
                            Self::refresh_find_matches(overlay);
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                };
                if changed {
                    self.render_find_overlay();
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 && GetKeyState(VK_RMENU.0 as i32) >= 0 };
                match vk {
                    k if k == VK_ESCAPE.0 => self.close_find_overlay(),
                    k if k == VK_BACK.0 => {
                        let changed = if let Some(overlay) = self.find_overlay.as_mut() {
                            overlay.high_surrogate = None;
                            let removed = if std::mem::take(&mut overlay.all_selected) || ctrl {
                                let had = !overlay.query.is_empty();
                                overlay.query.clear();
                                had
                            } else {
                                overlay.query.pop().is_some()
                            };
                            if removed {
                                Self::refresh_find_matches(overlay);
                            }
                            removed
                        } else {
                            false
                        };
                        if changed {
                            self.render_find_overlay();
                        }
                    }
                    k if ctrl && k == b'A' as u16 => {
                        if let Some(overlay) = self.find_overlay.as_mut() { overlay.all_selected = !overlay.query.is_empty(); }
                        self.render_find_overlay();
                    }
                    k if ctrl && k == b'V' as u16 => {
                        if let Some(text) = read_clipboard_text() {
                            let changed = if let Some(overlay) = self.find_overlay.as_mut() {
                                let mut added = false;
                                if std::mem::take(&mut overlay.all_selected) { overlay.query.clear(); added = true; }
                                for ch in text.chars().filter(|c| !c.is_control()) {
                                    if overlay.query.chars().count() >= MAX_QUERY_CHARS {
                                        break;
                                    }
                                    overlay.query.push(ch);
                                    added = true;
                                }
                                if added {
                                    Self::refresh_find_matches(overlay);
                                }
                                added
                            } else {
                                false
                            };
                            if changed {
                                self.render_find_overlay();
                            }
                        }
                    }
                    k if k == VK_DOWN.0 || k == VK_UP.0 || k == VK_NEXT.0 || k == VK_PRIOR.0 => {
                        let changed = if let Some(overlay) = self.find_overlay.as_mut() {
                            let n = Self::visible_find_count(overlay);
                            if n > 0 {
                                let prev = overlay.selected;
                                // The arrows go round; a page stops at the ends.
                                overlay.selected = if k == VK_DOWN.0 { (prev + 1) % n }
                                    else if k == VK_UP.0 { prev.checked_sub(1).unwrap_or(n - 1) }
                                    else if k == VK_NEXT.0 { (prev + MAX_RESULTS).min(n - 1) }
                                    else { prev.saturating_sub(MAX_RESULTS) };
                                overlay.first = scroll_to(overlay.selected, overlay.first, n);
                                overlay.selected != prev
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if changed {
                            self.render_find_overlay();
                        }
                    }
                    k if ctrl && k == VK_SPACE.0 => {
                        let picked = self.find_overlay.as_ref().and_then(|o| {
                            (!is_command_query(&o.query))
                                .then(|| o.matches.get(o.selected).map(|m| o.candidates[m.index].clone()))
                                .flatten()
                        });
                        if let Some(c) = picked {
                            self.close_find_overlay();
                            self.open_quick_look(c.group_id, c.gate_id, &c.parsing_name);
                        }
                    }
                    k if k == VK_RETURN.0 && !ctrl => self.activate_find_selection(false),
                    k if k == VK_TAB.0 || (k == VK_RETURN.0 && ctrl) => self.activate_find_selection(true),
                    _ => {}
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                let point = lparam_point(lparam);
                let changed = if let Some(overlay) = self.find_overlay.as_mut() {
                    let lay = compute_layout(overlay.dpi, Self::visible_find_count(overlay));
                    let hit = hit_row(&lay, overlay.dpi, point);
                    if hit != overlay.hovered {
                        overlay.hovered = hit;
                        if let Some(i) = hit {
                            overlay.selected = overlay.first + i;
                        }
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if changed {
                    self.render_find_overlay();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let point = lparam_point(lparam);
                let hit = self.find_overlay.as_ref().and_then(|o| {
                    let lay = compute_layout(o.dpi, Self::visible_find_count(o));
                    hit_row(&lay, o.dpi, point)
                });
                if let Some(i) = hit {
                    if let Some(o) = self.find_overlay.as_mut() {
                        o.selected = o.first + i;
                    }
                    self.activate_find_selection(false);
                }
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xffff) as i16 as i32;
                let changed = if let Some(overlay) = self.find_overlay.as_mut() {
                    let n = Self::visible_find_count(overlay);
                    if n > 0 && delta != 0 {
                        // The list moves under the pointer, and the row there stays the chosen one.
                        let (prev, row) = (overlay.first, overlay.selected - overlay.first);
                        let last_top = n.saturating_sub(MAX_RESULTS);
                        overlay.first = if delta < 0 { (prev + 3).min(last_top) } else { prev.saturating_sub(3) };
                        overlay.selected = (overlay.first + row).min(n - 1);
                        overlay.first != prev
                    } else {
                        false
                    }
                } else {
                    false
                };
                if changed {
                    self.render_find_overlay();
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn execute_palette_action(&mut self, action: PaletteAction) {
        match action {
            PaletteAction::ToggleClearView => self.qh_toggle(),
            PaletteAction::TogglePrivacy => self.toggle_privacy(),
            PaletteAction::FoldAll => {
                if self.layout.desktop_locked || !self.settings.rollup_enabled {
                    return;
                }
                let ids: Vec<u64> = self
                    .layout
                    .groups
                    .iter()
                    .filter(|g| g.roll == RollState::Expanded)
                    .map(|g| g.id)
                    .collect();
                if !ids.is_empty() {
                    self.finish_note_edit(true);
                    self.push_undo_before("fold all Corrals");
                    for g in &mut self.layout.groups {
                        if g.roll == RollState::Expanded {
                            g.roll = RollState::Manual;
                        }
                    }
                    self.record_desk_edit();
                    self.save();
                    self.refresh_all();
                }
            }
            PaletteAction::UnfoldAll => {
                if self.layout.desktop_locked {
                    return;
                }
                if self.layout.groups.iter().any(|g| g.roll == RollState::Manual) {
                    self.push_undo_before("unfold all Corrals");
                    for g in &mut self.layout.groups {
                        if g.roll == RollState::Manual {
                            g.roll = RollState::Expanded;
                        }
                    }
                    self.record_desk_edit();
                    self.save();
                    self.refresh_all();
                }
            }
            PaletteAction::ToggleCamouflage => {
                self.persist_setting(|s| s.desktop_blend_icons = !s.desktop_blend_icons);
                self.refresh_all();
            }
            PaletteAction::SetCamouflageStyle(style) => {
                self.persist_setting(|s| {
                    s.desktop_blend_icons = true;
                    s.desktop_blend_style = style.as_setting().into();
                });
                self.refresh_all();
            }
            PaletteAction::RunRoundUp => {
                let _ = self.apply_rules_now();
            }
            PaletteAction::SaveBackup => {
                if let Err(e) = self.snapshot_capture_automatic(crate::lang::tr("Quick backup")) {
                    log(&format!("find overlay: backup failed: {e}"));
                }
            }
            PaletteAction::UndoLayout => self.undo_layout(),
            PaletteAction::RedoLayout => self.redo_layout(),
            PaletteAction::SwitchRange(r) => {
                if self.settings.swipe_enabled && r != self.pages.current {
                    self.page_to(r);
                }
            }
            PaletteAction::NewNoteCorral => self.create_note_corral_quick(),
            PaletteAction::ToggleItemCounts => {
                self.persist_setting(|s| s.show_item_counts = !s.show_item_counts);
                self.refresh_all();
            }
            PaletteAction::ApplyPreset(preset) => self.apply_look_preset(preset),
            PaletteAction::RevertLookPreset => self.revert_look_preset(),
            PaletteAction::OpenSettings => self.open_settings_window(),
        }
    }

    fn activate_find_selection(&mut self, reveal_only: bool) {
        let cmd_action = self.find_overlay.as_ref().and_then(|o| {
            is_command_query(&o.query)
                .then(|| o.command_matches.get(o.selected).map(|&idx| o.commands[idx].action.clone()))
                .flatten()
        });
        if let Some(action) = cmd_action {
            self.close_find_overlay();
            self.execute_palette_action(action);
            return;
        }
        let picked = self.find_overlay.as_ref().and_then(|o| {
            o.matches.get(o.selected).map(|m| o.candidates[m.index].clone())
        });
        self.close_find_overlay();
        let Some(candidate) = picked else { return };

        if candidate.parsing_name.starts_with("::note:") {
            self.reveal_candidate(&candidate);
            if !reveal_only {
                if let Some(gid) = candidate.group_id {
                    self.start_note_edit(gid);
                }
            }
            return;
        }
        if !reveal_only {
            if let Some(gate_id) = candidate.gate_id {
                if candidate.is_folder {
                    self.reveal_candidate(&candidate);
                    if self.gate_open(&candidate.parsing_name, Some(gate_id)) {
                        return;
                    }
                }
            }
            if self.peek.is_on() {
                self.peek_exit(super::peek::Cause::Esc);
            }
            let _ = shell::open_item(&candidate.parsing_name);
            return;
        }
        self.reveal_candidate(&candidate);
    }

    fn reveal_candidate(&mut self, candidate: &Candidate) {
        // Switch Range if the item lives on a different Range. A Corral shown on every Range is here already.
        let everywhere = self.layout.groups.iter().any(|g| Some(g.id) == candidate.group_id && g.all_pages);
        if self.settings.swipe_enabled && !everywhere && candidate.range != self.pages.current {
            self.page_to(candidate.range);
        }
        // Switch tab, unfold, clear any conflicting search filter, and scroll into view.
        if let Some(group_id) = candidate.group_id {
            self.close_group_search(group_id);
            if self.layout.groups.iter().any(|g| g.id == group_id && !crate::tabs::body_visible(&self.layout.groups, g)) {
                self.select_tab(group_id);
            }
            if self.layout.groups.iter().any(|g| g.id == group_id && g.roll != RollState::Expanded) {
                self.toggle_roll(group_id);
            }
            let order = self.container_order(Some(group_id));
            if let Some(slot) = order.iter().position(|n| n.eq_ignore_ascii_case(&candidate.parsing_name)) {
                self.scroll_item_into_view(group_id, slot);
            }
            if let Some(hwnd) = self.groups.iter().find(|g| g.id == group_id).map(|g| g.hwnd) {
                self.peek_set_focus(hwnd);
            }
        }
        let before = self.selected_keys();
        for item in &mut self.items {
            item.selected = item.gate == candidate.gate_id
                && item.shell.parsing_name.eq_ignore_ascii_case(&candidate.parsing_name);
        }
        let key = ItemKey::new(candidate.gate_id, candidate.parsing_name.clone());
        self.selection.anchor = Some(key.clone());
        self.selection.focus = Some(key);
        self.repaint_selection(&before, candidate.group_id.is_none(), candidate.group_id);
    }
}

/// Where the rows on screen stand in the whole list, and whether the text is selected.
#[derive(Clone, Copy)]
struct ListPlace { first: usize, matches: usize, all_selected: bool }

#[allow(clippy::too_many_arguments)]
fn draw_overlay(
    ctx: &Ctx,
    lay: &OverlayLayout,
    dpi: u32,
    query: &str,
    rows: &[RowView<'_>],
    selected: usize,
    hovered: Option<usize>,
    total_candidates: usize,
    cmd_mode: bool,
    showing_recent: bool,
    private: bool,
    place: ListPlace,
) -> windows::core::Result<()> {
    let scale = dpi as f32 / 96.0;
    ctx.clear(Rgba::TRANSPARENT);

    let card = RectF::new(0.0, 0.0, lay.width as f32, lay.height as f32);
    let radius = 12.0 * scale;
    ctx.framed_rounded_rect(card, radius, scale, Rgba::new(24, 26, 32, 246), Rgba::new(76, 79, 86, 250))?;

    // Input bar.
    let input_r = RectF::new(lay.input.left as f32, lay.input.top as f32, lay.input.right as f32, lay.input.bottom as f32);
    let accent = if cmd_mode {
        Rgba::new(108, 174, 250, 230)
    } else {
        Rgba::new(224, 150, 56, 220)
    };
    ctx.framed_rounded_rect(input_r, 8.0 * scale, 1.4 * scale, Rgba::new(16, 18, 23, 240), accent)?;

    let icon_w = 34.0 * scale;
    let icon_style = TextStyle {
        family: crate::glyphs::FLUENT,
        size_px: 15.0 * scale,
        weight: 400,
        color: accent,
        align: Align::Center,
        shadow: None,
    };
    ctx.draw_text(
        if cmd_mode { "\u{E756}" } else { "\u{E721}" },
        RectF::new(input_r.left + 4.0 * scale, input_r.top, input_r.left + icon_w, input_r.bottom),
        &icon_style,
    )?;

    let text_rect = RectF::new(input_r.left + icon_w + 4.0 * scale, input_r.top, input_r.right - 12.0 * scale, input_r.bottom);
    let font_px = 15.0 * scale;
    let (display, color) = if query.is_empty() {
        (crate::lang::tr("Find any item, or type > for commands…"), Rgba::new(148, 154, 166, 215))
    } else {
        (query, Rgba::new(246, 248, 252, 255))
    };
    let input_style = TextStyle { family: style::FONT, size_px: font_px, weight: 400, color, align: Align::Left, shadow: None };
    ctx.with_clip(text_rect, |ctx| {
        if place.all_selected && !query.is_empty() {
            let width = measure_text(query, style::FONT, font_px, 400).map(|(w, _)| w).unwrap_or(0.0);
            ctx.fill_rect(RectF::new(text_rect.left, text_rect.top + 11.0 * scale, (text_rect.left + width).min(text_rect.right),
                text_rect.bottom - 11.0 * scale), Rgba::new(accent.r, accent.g, accent.b, 110))?;
        }
        ctx.draw_text(display, text_rect, &input_style)?;
        let caret_x = if query.is_empty() {
            text_rect.left
        } else {
            (text_rect.left + measure_text(query, style::FONT, font_px, 400).map(|(w, _)| w + 1.5).unwrap_or(0.0))
                .min(text_rect.right - 2.0 * scale)
        };
        ctx.fill_rect(
            RectF::new(caret_x, text_rect.top + 10.0 * scale, caret_x + (1.6 * scale).max(1.0), text_rect.bottom - 10.0 * scale),
            accent,
        )
    })?;

    // Results list.
    if rows.is_empty() {
        let msg = if cmd_mode {
            crate::lang::tr("No matching commands.")
        } else if total_candidates == 0 {
            if private { crate::lang::tr("Privacy mode hides your files. Type > for commands.") } else { crate::lang::tr("No desktop or Gate items available.") }
        } else {
            crate::lang::tr("No matching items.")
        };
        let empty_r = RectF::new(lay.input.left as f32, lay.list_top as f32, lay.input.right as f32, (lay.list_top + lay.row_h) as f32);
        let empty_style = TextStyle {
            family: style::FONT,
            size_px: 13.0 * scale,
            weight: 400,
            color: Rgba::new(160, 166, 178, 220),
            align: Align::Center,
            shadow: None,
        };
        ctx.draw_text(msg, empty_r, &empty_style)?;
    } else {
        for (i, row) in rows.iter().enumerate() {
            let r = row_rect(lay, dpi, i);
            let rf = RectF::new(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
            let is_sel = i == selected;
            let is_hot = hovered == Some(i);
            if is_sel {
                let fill = if cmd_mode { Rgba::new(108, 174, 250, 42) } else { Rgba::new(224, 150, 56, 44) };
                let border = if cmd_mode { Rgba::new(108, 174, 250, 165) } else { Rgba::new(224, 150, 56, 165) };
                ctx.fill_rounded_rect(rf, 7.0 * scale, fill)?;
                ctx.stroke_rounded_rect(rf, 7.0 * scale, 1.0 * scale, border)?;
                ctx.fill_rounded_rect(
                    RectF::new(rf.left + 2.0 * scale, rf.top + 6.0 * scale, rf.left + 5.0 * scale, rf.bottom - 6.0 * scale),
                    1.5 * scale,
                    accent,
                )?;
            } else if is_hot {
                ctx.fill_rounded_rect(rf, 7.0 * scale, Rgba::new(255, 255, 255, 18))?;
            }

            let icon_sz = 20.0 * scale;
            let icon_left = rf.left + 12.0 * scale;
            let icon_top = rf.top + (rf.bottom - rf.top - icon_sz) / 2.0;
            let icon_rect = RectF::new(icon_left, icon_top, icon_left + icon_sz, icon_top + icon_sz);

            let (title_text, pill_text) = match row {
                RowView::Item { candidate, icon, age } => {
                    if let Some(bmp) = icon {
                        ctx.draw_bitmap(&bmp.bgra_premultiplied, bmp.width, bmp.height, icon_rect, 1.0)?;
                    } else {
                        let glyph = if candidate.is_folder { "\u{E8B7}" } else { "\u{E8A5}" };
                        let g_style = TextStyle {
                            family: crate::glyphs::FLUENT,
                            size_px: 14.0 * scale,
                            weight: 400,
                            color: if candidate.is_folder { Rgba::new(224, 170, 86, 240) } else { Rgba::new(190, 198, 212, 230) },
                            align: Align::Center,
                            shadow: None,
                        };
                        ctx.draw_text(glyph, icon_rect, &g_style)?;
                    }
                    let pill = match age {
                        Some(a) => format!("{} · {}", candidate.location, a),
                        None => candidate.location.clone(),
                    };
                    (candidate.display_name.as_str(), pill)
                }
                RowView::Command(cmd) => {
                    let g_style = TextStyle {
                        family: crate::glyphs::FLUENT,
                        size_px: 14.0 * scale,
                        weight: 400,
                        color: Rgba::new(140, 192, 255, 245),
                        align: Align::Center,
                        shadow: None,
                    };
                    ctx.draw_text(cmd.glyph, icon_rect, &g_style)?;
                    (cmd.title.as_str(), cmd.category.to_string())
                }
            };

            let loc_font = 11.5 * scale;
            let loc_w = measure_text(&pill_text, style::FONT, loc_font, 400)
                .map(|(w, _)| (w + 16.0 * scale).min(210.0 * scale))
                .unwrap_or(90.0 * scale);
            let pill_r = RectF::new(
                rf.right - loc_w - 10.0 * scale,
                rf.top + 7.0 * scale,
                rf.right - 10.0 * scale,
                rf.bottom - 7.0 * scale,
            );
            ctx.fill_rounded_rect(pill_r, 5.0 * scale, Rgba::new(255, 255, 255, 20))?;
            let loc_style = TextStyle {
                family: style::FONT,
                size_px: loc_font,
                weight: 400,
                color: Rgba::new(186, 192, 204, 235),
                align: Align::Center,
                shadow: None,
            };
            ctx.with_clip(pill_r, |ctx| ctx.draw_text(&pill_text, pill_r, &loc_style))?;

            let name_r = RectF::new(icon_rect.right + 10.0 * scale, rf.top, (pill_r.left - 8.0 * scale).max(icon_rect.right + 10.0 * scale), rf.bottom);
            let name_style = TextStyle {
                family: style::FONT,
                size_px: 13.5 * scale,
                weight: if is_sel { 600 } else { 400 },
                color: Rgba::new(244, 246, 250, 255),
                align: Align::Left,
                shadow: None,
            };
            ctx.with_clip(name_r, |ctx| ctx.draw_text(title_text, name_r, &name_style))?;
        }
    }

    if place.matches > rows.len() {
        let track = (lay.list_top as f32 + 4.0 * scale, (lay.list_top + rows.len() as i32 * lay.row_h) as f32 - 4.0 * scale);
        let room = track.1 - track.0;
        let thumb = (room * rows.len() as f32 / place.matches as f32).max(18.0 * scale);
        let top = track.0 + (room - thumb) * place.first as f32 / (place.matches - rows.len()) as f32;
        let right = lay.width as f32 - 2.5 * scale;
        ctx.fill_rounded_rect(RectF::new(right - 3.0 * scale, top, right, top + thumb), 1.5 * scale, Rgba::new(255, 255, 255, 90))?;
    }

    // Subtle divider + footer hints.
    let div_y = lay.footer.top as f32;
    ctx.stroke_line(
        (lay.footer.left as f32, div_y),
        (lay.footer.right as f32, div_y),
        1.0,
        Rgba::new(255, 255, 255, 22),
    )?;
    let footer_r = RectF::new(lay.footer.left as f32 + 4.0 * scale, div_y, lay.footer.right as f32 - 4.0 * scale, lay.footer.bottom as f32);
    let hint_style = TextStyle {
        family: style::FONT,
        size_px: 11.0 * scale,
        weight: 400,
        color: Rgba::new(146, 152, 164, 220),
        align: Align::Left,
        shadow: None,
    };
    let hint = if cmd_mode {
        crate::lang::tr("Enter  Run command    ·    Esc  Close")
    } else {
        crate::lang::tr("Enter Open · Tab Reveal · Ctrl+Space Preview · > Commands")
    };
    ctx.draw_text(hint, footer_r, &hint_style)?;
    let count_label = if cmd_mode {
        if place.matches == 1 { crate::lang::tr("1 command").to_string() } else { crate::trf!("{} commands", place.matches) }
    } else if showing_recent {
        crate::lang::tr("Recent").to_string()
    } else {
        crate::trf!("{}{} of {}", place.matches, if place.matches == MAX_MATCHES { "+" } else { "" }, total_candidates)
    };
    let count_style = TextStyle { align: Align::Right, ..hint_style };
    ctx.draw_text(&count_label, footer_r, &count_style)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_layout_and_row_hits_scale_across_dpis() {
        for dpi in [96, 120, 144, 192, 240] {
            let lay = compute_layout(dpi, 5);
            assert_eq!(lay.width, to_px(WIDTH_DIP, dpi));
            assert_eq!(lay.row_count, 5);
            assert!(lay.input.bottom < lay.list_top);
            assert!(lay.footer.top > lay.list_top);
            for i in 0..5 {
                let r = row_rect(&lay, dpi, i);
                assert_eq!(hit_row(&lay, dpi, ((r.left + r.right) / 2, (r.top + r.bottom) / 2)), Some(i));
            }
            assert_eq!(hit_row(&lay, dpi, (lay.input.left + 10, lay.input.top + 10)), None);
        }
    }

    #[test]
    fn the_list_scrolls_only_as_far_as_the_chosen_row_needs() {
        assert_eq!(scroll_to(3, 0, 20), 0, "on screen already");
        assert_eq!(scroll_to(8, 0, 20), 1, "one below the last row");
        assert_eq!(scroll_to(19, 1, 20), 12, "the end shows a full page");
        assert_eq!(scroll_to(0, 12, 20), 0, "round to the top");
        assert_eq!(scroll_to(2, 0, 3), 0, "a short list never scrolls");
    }

    #[test]
    fn placement_clamps_inside_negative_and_small_monitors() {
        let neg = Rect::new(-1920, -1080, 0, 0);
        let (x, y) = place_on_monitor(neg, (540, 380));
        assert!(x >= neg.left && x + 540 <= neg.right);
        assert!(y >= neg.top && y + 380 <= neg.bottom);

        let tiny = Rect::new(0, 0, 400, 300);
        let (x, y) = place_on_monitor(tiny, (540, 380));
        assert_eq!((x, y), (0, 0));
    }

    #[test]
    fn command_mode_recents_and_relative_ages() {
        assert!(is_command_query("> fold"));
        assert_eq!(command_filter_text("  > fold "), "fold");
        assert!(!is_command_query("fold"));
        assert_eq!(format_relative_age(1000, 1020), "Just now");
        assert_eq!(format_relative_age(1000, 1300), "5m ago");
        assert_eq!(format_relative_age(1000, 8200), "2h ago");
        assert_eq!(format_relative_age(1000, 1000 + 86_400 * 3), "3d ago");

        let candidates = vec![
            Candidate { display_name: "old.txt".into(), parsing_name: "a".into(), location: "Desk".into(), group_id: None, gate_id: None, range: 0, is_folder: false },
            Candidate { display_name: "newest.png".into(), parsing_name: "b".into(), location: "Desk".into(), group_id: None, gate_id: None, range: 0, is_folder: false },
            Candidate { display_name: "mid.pdf".into(), parsing_name: "c".into(), location: "Desk".into(), group_id: None, gate_id: None, range: 0, is_folder: false },
        ];
        let mods = vec![Some(100), Some(500), Some(300)];
        let recents = rank_items_or_recent("", &candidates, &mods, 8);
        assert_eq!(recents.iter().map(|m| m.index).collect::<Vec<_>>(), vec![1, 2, 0]);

        let cmds = vec![
            CommandEntry { title: "Fold all Corrals".into(), category: "Layout", glyph: "", keywords: "collapse", action: PaletteAction::FoldAll },
            CommandEntry { title: "Save layout backup".into(), category: "Backup", glyph: "", keywords: "restore", action: PaletteAction::SaveBackup },
        ];
        assert_eq!(rank_commands(">", &cmds, 8), vec![0, 1]);
        assert_eq!(rank_commands("> back", &cmds, 8), vec![1]);
    }
}
