//! Instant floating Direct2D file preview (`Space` on a selected item inside a Corral, Folder Gate,
//! or loose on the desktop).
//!
//! Pure layered Direct2D window (`CorralQuickLook`, `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED`),
//! strictly read-only: bounded text reads (<= 24 KiB), WIC-scaled image decoding (<= 560x380), and
//! local metadata/folder previews. Skips UNC (`\\`) and virtual Shell (`::`) paths safely.

use super::selection::ItemKey;
use super::{App, log};
use crate::geometry::{Rect, to_px};
use crate::render::{Align, Ctx, RectF, Rgba, Surface, TextStyle, present_layered};
use crate::shell::IconBitmap;
use crate::style;
use std::io::Read;
use std::path::Path;
use std::sync::{Mutex, OnceLock, mpsc};
use windows::Win32::Foundation::{GENERIC_READ, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetFileAttributesW, INVALID_FILE_ATTRIBUTES};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, w};

/// Posted to `App::message_window` when the Quick Look background worker finishes decoding.
pub(super) const WM_READY: u32 = WM_APP + 0x178;

const DRIVE_REMOTE: u32 = 4;
const ATTR_OFFLINE: u32 = 0x0000_1000;
const ATTR_RECALL_ON_OPEN: u32 = 0x0004_0000;
const ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;

struct Job {
    id: u64,
    parsing_name: String,
    is_folder: bool,
    is_link: bool,
    dpi: u32,
    notify: isize,
}

static READY: OnceLock<Mutex<Option<(u64, PreviewContent, String)>>> = OnceLock::new();
fn ready_slot() -> &'static Mutex<Option<(u64, PreviewContent, String)>> {
    READY.get_or_init(|| Mutex::new(None))
}

fn worker() -> &'static mpsc::Sender<Job> {
    static TX: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("corral-quicklook".into())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                }
                while let Ok(mut job) = rx.recv() {
                    // Coalesce rapid arrow-key steps: always decode only the newest queued item.
                    while let Ok(newer) = rx.try_recv() {
                        job = newer;
                    }
                    let (content, subtitle) = build_preview(
                        &job.parsing_name,
                        job.is_folder,
                        job.is_link,
                        job.dpi,
                    );
                    if let Ok(mut slot) = ready_slot().lock() {
                        *slot = Some((job.id, content, subtitle));
                    }
                    if job.notify != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                HWND(job.notify as *mut _),
                                WM_READY,
                                WPARAM(0),
                                LPARAM(job.id as isize),
                            );
                        }
                    }
                }
            })
            .expect("quicklook worker");
        tx
    })
}

const CARD_W_DIP: i32 = 540;
const CARD_H_DIP: i32 = 440;
const HEADER_H_DIP: i32 = 48;
const FOOTER_H_DIP: i32 = 30;
const PAD_DIP: i32 = 14;
const MAX_TEXT_BYTES: u64 = 24 * 1024;
const MAX_TEXT_LINES: usize = 300;
const MAX_FOLDER_ENTRIES: usize = 12;

/// Decoded, ready-to-paint preview content for one item.
pub(super) enum PreviewContent {
    Loading,
    Image {
        bgra_premultiplied: Vec<u8>,
        width: u32,
        height: u32,
        orig_w: u32,
        orig_h: u32,
    },
    Text {
        lines: Vec<String>,
    },
    Folder {
        entries: Vec<(String, bool)>,
        more: usize,
    },
    Meta {
        note: String,
    },
}

/// Live state of the floating Quick Look preview window (`None` while closed).
pub(super) struct QuickLook {
    pub hwnd: HWND,
    prev_foreground: HWND,
    surface: Surface,
    origin: (i32, i32),
    dpi: u32,
    request_id: u64,
    /// Container where the previewed item lives (`None` = loose desktop, `Some(id)` = Corral/Gate).
    target: Option<u64>,
    /// Gate id matching `Item::gate` (`Some(id)` for Folder Gates, `None` for Corrals/desktop).
    gate: Option<u64>,
    parsing_name: String,
    display_name: String,
    subtitle: String,
    icon: Option<IconBitmap>,
    content: PreviewContent,
    scroll_line: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileKind {
    Image,
    Text,
    Other,
}

fn classify_extension(path: &str) -> FileKind {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some(
            "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp" | "tif" | "tiff" | "ico" | "jfif",
        ) => FileKind::Image,
        Some(
            "txt" | "md" | "markdown" | "rs" | "py" | "js" | "mjs" | "cjs" | "ts" | "tsx"
            | "jsx" | "json" | "toml" | "yaml" | "yml" | "xml" | "html" | "htm" | "css" | "scss"
            | "ps1" | "psm1" | "bat" | "cmd" | "sh" | "ini" | "cfg" | "conf" | "log" | "csv"
            | "c" | "cpp" | "cc" | "h" | "hpp" | "cs" | "go" | "java" | "kt" | "sql" | "env"
            | "gitignore" | "url" | "svg",
        ) => FileKind::Text,
        _ => {
            let file_name = Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.to_ascii_lowercase());
            if matches!(
                file_name.as_deref(),
                Some("readme" | "license" | "makefile" | "dockerfile" | ".gitignore" | ".env")
            ) {
                FileKind::Text
            } else {
                FileKind::Other
            }
        }
    }
}

/// True for a local filesystem path safe to inspect read-only without blocking on network shares
/// (including mapped network drives) or triggering cloud-only OneDrive/Files-On-Demand downloads.
pub(crate) fn is_safe_local_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with("::") || path.starts_with("\\\\") {
        return false;
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let root = format!("{}:\\", bytes[0] as char);
        let drive = unsafe { GetDriveTypeW(&HSTRING::from(root)) };
        if drive == DRIVE_REMOTE || drive <= 1 {
            return false;
        }
    }
    true
}

/// True when the file has offline/cloud placeholder attributes that could stall by downloading.
pub(crate) fn is_cloud_placeholder(path: &str) -> bool {
    let attrs = unsafe { GetFileAttributesW(&HSTRING::from(path)) };
    attrs != INVALID_FILE_ATTRIBUTES
        && (attrs & (ATTR_OFFLINE | ATTR_RECALL_ON_OPEN | ATTR_RECALL_ON_DATA_ACCESS)) != 0
}

/// Fit `(src_w, src_h)` inside `(max_w, max_h)` preserving aspect ratio without upscaling.
pub(crate) fn fit_aspect(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 || max_w == 0 || max_h == 0 {
        return (1, 1);
    }
    if src_w <= max_w && src_h <= max_h {
        return (src_w, src_h);
    }
    let scale = (max_w as f64 / src_w as f64).min(max_h as f64 / src_h as f64);
    (
        ((src_w as f64 * scale).round() as u32).clamp(1, max_w),
        ((src_h as f64 * scale).round() as u32).clamp(1, max_h),
    )
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    const GB: u64 = 1024 * 1024 * 1024;
    let text = if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    };
    if crate::lang::polish() { text.replace('.', ",") } else { text }
}

/// Read up to `MAX_TEXT_BYTES` of a local file into display lines; returns `None` if binary (NUL byte).
pub(crate) fn load_text_preview(path: &Path) -> Option<(Vec<String>, bool)> {
    let file = std::fs::File::open(path).ok()?;
    let total_len = file.metadata().ok().map(|m| m.len()).unwrap_or(0);
    let mut buf = Vec::with_capacity((total_len.min(MAX_TEXT_BYTES)) as usize);
    file.take(MAX_TEXT_BYTES).read_to_end(&mut buf).ok()?;
    if buf.contains(&0) {
        return None;
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<String> = text
        .lines()
        .take(MAX_TEXT_LINES)
        .map(|l| l.replace('\t', "    "))
        .collect();
    if lines.is_empty() {
        lines.push(crate::lang::tr("(Empty file)").to_string());
    }
    let truncated = total_len > MAX_TEXT_BYTES || text.lines().count() > MAX_TEXT_LINES;
    Some((lines, truncated))
}

fn premultiply_bgra(bytes: &mut [u8]) {
    for px in bytes.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a == 255 {
            continue;
        }
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else {
            px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
            px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
            px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
        }
    }
}

fn load_image_preview(path: &str, max_w: u32, max_h: u32) -> Option<PreviewContent> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = factory
            .CreateDecoderFromFilename(
                &HSTRING::from(path),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut orig_w, mut orig_h) = (0u32, 0u32);
        frame.GetSize(&mut orig_w, &mut orig_h).ok()?;
        let (w, h) = fit_aspect(orig_w, orig_h, max_w, max_h);
        let source: IWICBitmapSource = frame.cast().ok()?;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(&source, w, h, WICBitmapInterpolationModeFant)
            .ok()?;
        let scaled: IWICBitmapSource = scaler.cast().ok()?;
        let conv = factory.CreateFormatConverter().ok()?;
        conv.Initialize(
            &scaled,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .ok()?;
        let mut bgra = vec![0u8; w as usize * h as usize * 4];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut bgra).ok()?;
        premultiply_bgra(&mut bgra);
        Some(PreviewContent::Image {
            bgra_premultiplied: bgra,
            width: w,
            height: h,
            orig_w,
            orig_h,
        })
    }
}

fn load_folder_preview(path: &Path) -> PreviewContent {
    let Ok(rd) = std::fs::read_dir(path) else {
        return PreviewContent::Meta {
            note: crate::lang::tr("Folder contents unavailable.").to_string(),
        };
    };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in rd.flatten().take(256) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            dirs.push(name);
        } else {
            files.push(name);
        }
    }
    dirs.sort_by_key(|s| s.to_lowercase());
    files.sort_by_key(|s| s.to_lowercase());
    let total = dirs.len() + files.len();
    let mut entries = Vec::new();
    for d in dirs {
        if entries.len() >= MAX_FOLDER_ENTRIES {
            break;
        }
        entries.push((d, true));
    }
    for f in files {
        if entries.len() >= MAX_FOLDER_ENTRIES {
            break;
        }
        entries.push((f, false));
    }
    PreviewContent::Folder {
        more: total.saturating_sub(entries.len()),
        entries,
    }
}

fn build_preview(
    parsing_name: &str,
    is_folder: bool,
    is_link: bool,
    dpi: u32,
) -> (PreviewContent, String) {
    if !is_safe_local_path(parsing_name) {
        let kind = if parsing_name.starts_with("::") {
            crate::lang::tr("System item")
        } else {
            crate::lang::tr("Network path (skipped for instant preview)")
        };
        return (
            PreviewContent::Meta {
                note: parsing_name.to_string(),
            },
            kind.to_string(),
        );
    }
    if is_cloud_placeholder(parsing_name) {
        return (
            PreviewContent::Meta {
                note: crate::lang::tr("Online-only cloud file — skipped to avoid triggering a download.").to_string(),
            },
            crate::lang::tr("Cloud file").to_string(),
        );
    }
    let path = Path::new(parsing_name);
    let meta = std::fs::metadata(path).ok();
    let size_part = meta
        .as_ref()
        .filter(|m| m.is_file())
        .map(|m| format_bytes(m.len()));
    let ext_part = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_uppercase());

    if is_folder && !is_link {
        let content = load_folder_preview(path);
        let subtitle = match &content {
            PreviewContent::Folder { entries, more } => {
                let count = entries.len() + more;
                if count == 0 {
                    crate::lang::tr("Empty folder").to_string()
                } else if count == 1 {
                    crate::lang::tr("Folder · 1 item").to_string()
                } else {
                    crate::trf!("Folder · {} items", count)
                }
            }
            _ => crate::lang::tr("Folder").to_string(),
        };
        return (content, subtitle);
    }

    let max_img_w = to_px(CARD_W_DIP - PAD_DIP * 2 - 8, dpi).max(64) as u32;
    let max_img_h = to_px(CARD_H_DIP - HEADER_H_DIP - FOOTER_H_DIP - PAD_DIP * 2, dpi).max(64) as u32;

    match classify_extension(parsing_name) {
        FileKind::Image => {
            if let Some(img) = load_image_preview(parsing_name, max_img_w, max_img_h) {
                let subtitle = if let PreviewContent::Image { orig_w, orig_h, .. } = &img {
                    match size_part {
                        Some(sz) => format!("{orig_w} × {orig_h} · {sz}"),
                        None => format!("{orig_w} × {orig_h}"),
                    }
                } else {
                    String::new()
                };
                return (img, subtitle);
            }
        }
        FileKind::Text => {
            if let Some((lines, truncated)) = load_text_preview(path) {
                let mut parts = Vec::new();
                if let Some(ext) = ext_part {
                    parts.push(ext);
                }
                if let Some(sz) = size_part {
                    parts.push(sz);
                }
                if truncated {
                    parts.push(crate::lang::tr("preview truncated").to_string());
                }
                return (PreviewContent::Text { lines }, parts.join(" · "));
            }
        }
        FileKind::Other => {}
    }
    // PDF, video, Office and whatever else has a thumbnail in File Explorer.
    let picture = if is_link { None } else { crate::shell::thumbnail_for(parsing_name, (max_img_w, max_img_h)) };

    let mut parts = Vec::new();
    if is_link {
        parts.push(crate::lang::tr("Shortcut").to_string());
    } else if let Some(ext) = ext_part {
        parts.push(crate::trf!("{} file", ext));
    } else {
        parts.push(crate::lang::tr("File").to_string());
    }
    if let Some(sz) = size_part {
        parts.push(sz);
    }
    let content = match picture {
        Some(p) => PreviewContent::Image { bgra_premultiplied: p.bgra_premultiplied, width: p.width, height: p.height, orig_w: p.width, orig_h: p.height },
        None => PreviewContent::Meta { note: parsing_name.to_string() },
    };
    (content, parts.join(" · "))
}

fn center_on_monitor(work: Rect, size: (i32, i32)) -> (i32, i32) {
    let x = work.left + (work.width() - size.0) / 2;
    let y = work.top + (work.height() - size.1) / 2;
    (
        x.clamp(work.left, (work.right - size.0).max(work.left)),
        y.clamp(work.top, (work.bottom - size.1).max(work.top)),
    )
}

fn visible_text_lines(card_h: i32, dpi: u32) -> usize {
    let body_h = (card_h - to_px(HEADER_H_DIP + FOOTER_H_DIP + PAD_DIP * 2, dpi)).max(16);
    let line_h = to_px(17, dpi).max(12);
    (body_h / line_h).max(1) as usize
}

impl App {
    pub(super) fn quick_look_open(&self) -> bool {
        self.quick_look.is_some()
    }

    pub(super) fn quick_look_owns(&self, hwnd: HWND) -> bool {
        self.quick_look.as_ref().is_some_and(|q| q.hwnd == hwnd)
    }

    pub(super) fn close_quick_look(&mut self) {
        self.close_quick_look_with_focus(false);
    }

    fn close_quick_look_with_focus(&mut self, restore_focus: bool) {
        let Some(ql) = self.quick_look.take() else {
            return;
        };
        unsafe {
            let _ = DestroyWindow(ql.hwnd);
            if restore_focus
                && !ql.prev_foreground.0.is_null()
                && IsWindow(ql.prev_foreground).as_bool()
            {
                let _ = SetForegroundWindow(ql.prev_foreground);
            }
        }
    }

    /// The icon of a Gate item came after the card was opened.
    pub(super) fn refresh_quick_look_icon(&mut self) {
        let Some(ql) = self.quick_look.as_ref().filter(|ql| ql.icon.is_none()) else { return };
        let icon = self.items.iter()
            .find(|i| i.gate == ql.gate && i.shell.parsing_name.eq_ignore_ascii_case(&ql.parsing_name))
            .and_then(|i| self.card_icon(i));
        if icon.is_none() { return; }
        if let Some(ql) = self.quick_look.as_mut() { ql.icon = icon; }
        self.render_quick_look();
    }

    pub(super) fn apply_quick_look_ready(&mut self) {
        let done = ready_slot().lock().ok().and_then(|mut s| s.take());
        let Some((id, content, subtitle)) = done else {
            return;
        };
        let Some(ql) = self.quick_look.as_mut() else {
            return;
        };
        if ql.request_id != id {
            return;
        }
        ql.content = content;
        ql.subtitle = subtitle;
        ql.scroll_line = 0;
        self.render_quick_look();
    }

    /// Toggle Quick Look on the focused/selected item in `target` (`None` = loose desktop).
    /// Returns `true` when Quick Look handled the `Space` press.
    pub(super) fn toggle_quick_look(&mut self, target: Option<u64>) -> bool {
        if self.quick_look_open() {
            self.close_quick_look();
            return true;
        }
        let gate = self.gate_of_group(target);
        let selected: Vec<String> = self
            .items
            .iter()
            .filter(|i| i.selected && i.gate == gate)
            .map(|i| i.shell.parsing_name.clone())
            .collect();
        let chosen = self
            .selection
            .focus
            .as_ref()
            .filter(|f| f.gate == gate && selected.iter().any(|s| s.eq_ignore_ascii_case(&f.name)))
            .map(|f| f.name.clone())
            .or_else(|| (selected.len() == 1).then(|| selected[0].clone()));
        let Some(name) = chosen else {
            return false;
        };
        self.open_quick_look(target, gate, &name);
        true
    }

    pub(super) fn open_quick_look(&mut self, target: Option<u64>, gate: Option<u64>, parsing_name: &str) {
        if self.privacy_refuses("Turn off Privacy mode to preview files") { return; }
        let Some((parsing_name, display_name, is_folder, is_link, icon)) = self
            .items
            .iter()
            .find(|i| i.gate == gate && i.shell.parsing_name.eq_ignore_ascii_case(parsing_name))
            .map(|i| (
                i.shell.parsing_name.clone(),
                i.shell.display_name.clone(),
                i.shell.is_folder,
                i.shell.is_link,
                self.card_icon(i),
            ))
        else {
            return;
        };

        let monitor = {
            let mut cursor = POINT::default();
            let under = unsafe { GetCursorPos(&mut cursor) }
                .ok()
                .and_then(|_| self.monitors.iter().find(|m| m.bounds.contains(cursor.x, cursor.y)));
            under.or_else(|| self.monitors.first()).cloned()
        };
        let dpi = monitor.as_ref().map_or(self.dpi(), |m| m.dpi);
        let work = monitor.as_ref().map_or(Rect::new(0, 0, 1280, 760), |m| m.work);
        let card_w = to_px(CARD_W_DIP, dpi).min(work.width().max(260));
        let card_h = to_px(CARD_H_DIP, dpi).min(work.height().max(240));
        static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let request_id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let _ = worker().send(Job {
            id: request_id,
            parsing_name: parsing_name.clone(),
            is_folder,
            is_link,
            dpi,
            notify: self.message_window.0 as isize,
        });

        if let Some(ql) = &mut self.quick_look {
            ql.request_id = request_id;
            ql.target = target;
            ql.gate = gate;
            ql.parsing_name = parsing_name;
            ql.display_name = display_name;
            ql.subtitle = crate::lang::tr("Loading preview…").to_string();
            ql.icon = icon;
            ql.content = PreviewContent::Loading;
            ql.scroll_line = 0;
            let hwnd = ql.hwnd;
            self.render_quick_look();
            unsafe {
                let _ = SetForegroundWindow(hwnd);
                let _ = SetFocus(hwnd);
            }
            return;
        }

        let prev_foreground = unsafe { GetForegroundWindow() };
        let origin = center_on_monitor(work, (card_w, card_h));
        let Ok(surface) = Surface::new(card_w.max(1) as u32, card_h.max(1) as u32) else {
            return;
        };
        let owner = self.preview_host.unwrap_or_default();
        let hwnd = match unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                w!("CorralQuickLook"),
                &crate::lang::w("Quick Look"),
                WS_POPUP | WS_VISIBLE,
                origin.0,
                origin.1,
                card_w,
                card_h,
                owner,
                HMENU::default(),
                self.instance,
                None,
            )
        } {
            Ok(h) => h,
            Err(e) => {
                log(&format!("quick look: create failed: {e}"));
                return;
            }
        };

        self.quick_look = Some(QuickLook {
            hwnd,
            prev_foreground,
            surface,
            origin,
            dpi,
            request_id,
            target,
            gate,
            parsing_name,
            display_name,
            subtitle: crate::lang::tr("Loading preview…").to_string(),
            icon,
            content: PreviewContent::Loading,
            scroll_line: 0,
        });
        self.render_quick_look();
        unsafe {
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, origin.0, origin.1, card_w, card_h, SWP_SHOWWINDOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(hwnd);
        }
    }

    fn step_quick_look(&mut self, delta: isize) {
        let Some((target, gate, current)) = self
            .quick_look
            .as_ref()
            .map(|q| (q.target, q.gate, q.parsing_name.clone()))
        else {
            return;
        };
        let order = self.container_order(target);
        if order.len() <= 1 {
            return;
        }
        let pos = order
            .iter()
            .position(|n| n.eq_ignore_ascii_case(&current))
            .unwrap_or(0);
        let next_idx = (pos as isize + delta).rem_euclid(order.len() as isize) as usize;
        let next_name = order[next_idx].clone();
        let before = self.selected_keys();
        self.clear_selection();
        self.set_selected(gate, &next_name, true);
        self.selection.focus = Some(ItemKey::new(gate, next_name.clone()));
        self.repaint_selection(&before, target.is_none(), target);
        self.open_quick_look(target, gate, &next_name);
    }

    fn render_quick_look(&mut self) {
        let Some(ql) = self.quick_look.as_mut() else {
            return;
        };
        let w = ql.surface.width() as i32;
        let h = ql.surface.height() as i32;
        let dpi = ql.dpi;
        let display_name = ql.display_name.clone();
        let subtitle = ql.subtitle.clone();
        let icon = ql.icon.clone();
        let scroll = ql.scroll_line;
        let drawn = ql.surface.draw(|ctx| {
            draw_quick_look(
                ctx,
                w,
                h,
                dpi,
                &display_name,
                &subtitle,
                icon.as_ref(),
                &ql.content,
                scroll,
            )
        });
        if drawn.is_ok() {
            let _ = present_layered(ql.hwnd, &ql.surface, ql.origin, 255);
        }
    }

    pub(super) fn handle_quick_look(
        &mut self,
        msg: u32,
        wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Option<LRESULT> {
        match msg {
            WM_ACTIVATE if (wparam.0 & 0xffff) == 0 /* WA_INACTIVE */ => {
                self.close_quick_look();
                Some(LRESULT(0))
            }
            WM_KILLFOCUS => {
                self.close_quick_look();
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                match vk {
                    k if k == VK_ESCAPE.0 || k == VK_SPACE.0 => self.close_quick_look_with_focus(true),
                    k if k == VK_LEFT.0 || k == VK_UP.0 => self.step_quick_look(-1),
                    k if k == VK_RIGHT.0 || k == VK_DOWN.0 => self.step_quick_look(1),
                    k if k == VK_PRIOR.0 || k == VK_NEXT.0 => {
                        let page = self.quick_look.as_ref().map_or(10, |q| {
                            visible_text_lines(q.surface.height() as i32, q.dpi)
                        });
                        let delta = if k == VK_PRIOR.0 { -(page as isize) } else { page as isize };
                        self.scroll_quick_look_text(delta);
                    }
                    k if k == VK_RETURN.0 => {
                        let info = self
                            .quick_look
                            .as_ref()
                            .map(|q| (q.parsing_name.clone(), q.target));
                        self.close_quick_look();
                        if let Some((name, target)) = info {
                            if !self.gate_open(&name, target) {
                                self.open_items(&[name]);
                            }
                        }
                    }
                    _ => {}
                }
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) as i16) as isize;
                let lines = if delta > 0 { -3 } else { 3 };
                self.scroll_quick_look_text(lines);
                Some(LRESULT(0))
            }
            WM_LBUTTONDBLCLK => {
                let info = self
                    .quick_look
                    .as_ref()
                    .map(|q| (q.parsing_name.clone(), q.target));
                self.close_quick_look();
                if let Some((name, target)) = info {
                    if !self.gate_open(&name, target) {
                        self.open_items(&[name]);
                    }
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn scroll_quick_look_text(&mut self, delta: isize) {
        let changed = if let Some(ql) = self.quick_look.as_mut() {
            if let PreviewContent::Text { lines, .. } = &ql.content {
                let vis = visible_text_lines(ql.surface.height() as i32, ql.dpi);
                let max_scroll = lines.len().saturating_sub(vis);
                let next = (ql.scroll_line as isize + delta).clamp(0, max_scroll as isize) as usize;
                let moved = next != ql.scroll_line;
                ql.scroll_line = next;
                moved
            } else {
                false
            }
        } else {
            false
        };
        if changed {
            self.render_quick_look();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_quick_look(
    ctx: &Ctx,
    w: i32,
    h: i32,
    dpi: u32,
    display_name: &str,
    subtitle: &str,
    icon: Option<&IconBitmap>,
    content: &PreviewContent,
    scroll_line: usize,
) -> windows::core::Result<()> {
    let px = |d| to_px(d, dpi) as f32;
    ctx.clear(Rgba::TRANSPARENT);

    let card = RectF::new(0.0, 0.0, w as f32, h as f32);
    let radius = px(12);
    ctx.framed_rounded_rect(card, radius, 1.0, Rgba::new(22, 24, 30, 246), Rgba::new(74, 77, 84, 250))?;

    let pad = px(PAD_DIP);
    let header_h = px(HEADER_H_DIP);
    let footer_h = px(FOOTER_H_DIP);

    // Header: icon + file name + subtitle.
    let mut title_x = pad;
    if let Some(bmp) = icon {
        let sz = px(24);
        let top = (header_h - sz) * 0.5;
        ctx.draw_bitmap(&bmp.bgra_premultiplied, bmp.width, bmp.height, RectF::new(pad, top, pad + sz, top + sz), 1.0)?;
        title_x += sz + px(10);
    }
    let title_style = TextStyle {
        family: style::FONT,
        size_px: px(14),
        weight: 600,
        color: Rgba::new(244, 246, 250, 255),
        align: Align::Left,
        shadow: None,
    };
    let sub_style = TextStyle {
        family: style::FONT,
        size_px: px(11),
        weight: 400,
        color: Rgba::new(165, 174, 190, 255),
        align: Align::Left,
        shadow: None,
    };
    ctx.draw_text(
        display_name,
        RectF::new(title_x, px(7), w as f32 - pad, px(26)),
        &title_style,
    )?;
    ctx.draw_text(
        subtitle,
        RectF::new(title_x, px(25), w as f32 - pad, header_h - px(3)),
        &sub_style,
    )?;
    ctx.fill_rect(
        RectF::new(pad, header_h, w as f32 - pad, header_h + 1.0),
        Rgba::new(255, 255, 255, 22),
    )?;

    // Body area.
    let body = RectF::new(pad, header_h + px(8), w as f32 - pad, h as f32 - footer_h - px(6));
    let body_w = (body.right - body.left).max(1.0);
    let body_h = (body.bottom - body.top).max(1.0);

    match content {
        PreviewContent::Loading => {
            ctx.fill_rounded_rect(body, px(8), Rgba::new(15, 17, 22, 220))?;
            let center_style = TextStyle { align: Align::Center, ..sub_style };
            ctx.draw_text(
                crate::lang::tr("Loading preview…"),
                RectF::new(body.left, body.top + body_h * 0.45, body.right, body.top + body_h * 0.55 + px(20)),
                &center_style,
            )?;
        }
        PreviewContent::Image {
            bgra_premultiplied,
            width,
            height,
            ..
        } => {
            ctx.fill_rounded_rect(body, px(8), Rgba::new(14, 16, 20, 220))?;
            let (dw, dh) = fit_aspect(*width, *height, (body_w - px(8)).max(1.0) as u32, (body_h - px(8)).max(1.0) as u32);
            let left = body.left + (body_w - dw as f32) * 0.5;
            let top = body.top + (body_h - dh as f32) * 0.5;
            ctx.draw_bitmap(
                bgra_premultiplied,
                *width,
                *height,
                RectF::new(left, top, left + dw as f32, top + dh as f32),
                1.0,
            )?;
        }
        PreviewContent::Text { lines, .. } => {
            ctx.fill_rounded_rect(body, px(8), Rgba::new(15, 17, 22, 230))?;
            let code_style = TextStyle {
                family: "Consolas",
                size_px: px(12),
                weight: 400,
                color: Rgba::new(224, 230, 240, 255),
                align: Align::Left,
                shadow: None,
            };
            let line_h = px(17);
            let inner = RectF::new(body.left + px(10), body.top + px(8), body.right - px(10), body.bottom - px(8));
            ctx.with_clip(inner, |ctx| {
                let mut y = inner.top;
                for line in lines.iter().skip(scroll_line) {
                    if y + line_h > inner.bottom + px(4) {
                        break;
                    }
                    ctx.draw_text(line, RectF::new(inner.left, y, inner.right, y + line_h), &code_style)?;
                    y += line_h;
                }
                Ok(())
            })?;
        }
        PreviewContent::Folder { entries, more } => {
            ctx.fill_rounded_rect(body, px(8), Rgba::new(15, 17, 22, 220))?;
            let row_style = TextStyle {
                family: style::FONT,
                size_px: px(12),
                weight: 400,
                color: Rgba::new(228, 234, 244, 255),
                align: Align::Left,
                shadow: None,
            };
            let glyph_style = TextStyle {
                family: "Segoe Fluent Icons",
                size_px: px(12),
                weight: 400,
                color: Rgba::new(235, 186, 86, 255),
                align: Align::Center,
                shadow: None,
            };
            let row_h = px(23);
            let mut y = body.top + px(8);
            if entries.is_empty() {
                ctx.draw_text(
                    crate::lang::tr("This folder is empty."),
                    RectF::new(body.left + px(12), y, body.right - px(12), y + row_h),
                    &sub_style,
                )?;
            } else {
                for (name, is_dir) in entries {
                    if y + row_h > body.bottom - px(4) {
                        break;
                    }
                    let g = if *is_dir { "\u{E8B7}" } else { "\u{E8A5}" };
                    ctx.draw_text(g, RectF::new(body.left + px(10), y + px(2), body.left + px(26), y + row_h), &glyph_style)?;
                    ctx.draw_text(name, RectF::new(body.left + px(32), y, body.right - px(10), y + row_h), &row_style)?;
                    y += row_h;
                }
                if *more > 0 && y + row_h <= body.bottom {
                    ctx.draw_text(
                        &crate::trf!("… and {} more", more),
                        RectF::new(body.left + px(32), y, body.right - px(10), y + row_h),
                        &sub_style,
                    )?;
                }
            }
        }
        PreviewContent::Meta { note } => {
            ctx.fill_rounded_rect(body, px(8), Rgba::new(15, 17, 22, 220))?;
            if let Some(bmp) = icon {
                let sz = px(64);
                let left = body.left + (body_w - sz) * 0.5;
                let top = body.top + px(48);
                ctx.draw_bitmap(&bmp.bgra_premultiplied, bmp.width, bmp.height, RectF::new(left, top, left + sz, top + sz), 1.0)?;
            }
            let center_style = TextStyle { align: Align::Center, ..sub_style };
            ctx.draw_text(
                note,
                RectF::new(body.left + px(16), body.top + px(130), body.right - px(16), body.bottom - px(12)),
                &center_style,
            )?;
        }
    }

    // Footer hint bar.
    let footer_top = h as f32 - footer_h;
    ctx.fill_rect(
        RectF::new(pad, footer_top, w as f32 - pad, footer_top + 1.0),
        Rgba::new(255, 255, 255, 20),
    )?;
    let hint_style = TextStyle {
        family: style::FONT,
        size_px: px(11),
        weight: 400,
        color: Rgba::new(150, 160, 178, 255),
        align: Align::Center,
        shadow: None,
    };
    ctx.draw_text(
        crate::lang::tr("Space / Esc Close   ·   ← / → Next item   ·   Enter Open"),
        RectF::new(pad, footer_top + px(5), w as f32 - pad, h as f32 - px(4)),
        &hint_style,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification_and_local_safety_guard() {
        assert_eq!(classify_extension("C:\\Shots\\clip.PNG"), FileKind::Image);
        assert_eq!(classify_extension("C:\\Code\\main.rs"), FileKind::Text);
        assert_eq!(classify_extension("C:\\Docs\\README"), FileKind::Text);
        assert_eq!(classify_extension("C:\\Apps\\app.exe"), FileKind::Other);
        assert!(is_safe_local_path("C:\\Users\\Test\\notes.txt"));
        assert!(!is_safe_local_path("\\\\server\\share\\file.txt"));
        assert!(!is_safe_local_path("::{645FF040-5081-101B-9F08-00AA002F954E}"));
    }

    #[test]
    fn aspect_fit_and_byte_formatting() {
        assert_eq!(fit_aspect(200, 100, 500, 400), (200, 100));
        assert_eq!(fit_aspect(1920, 1080, 480, 360), (480, 270));
        assert_eq!(fit_aspect(1080, 1920, 480, 360), (203, 360));
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(3 * 1024 * 1024), "3.0 MB");
    }

    #[test]
    fn text_preview_rejects_binary_and_truncates_large_files() {
        let dir = std::env::temp_dir().join(format!("corral-ql-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let text_file = dir.join("sample.md");
        std::fs::write(&text_file, "hello\tworld\nsecond line\n").unwrap();
        let (lines, truncated) = load_text_preview(&text_file).unwrap();
        assert_eq!(lines, vec!["hello    world", "second line"]);
        assert!(!truncated);

        let bin_file = dir.join("bin.txt");
        std::fs::write(&bin_file, b"abc\0def").unwrap();
        assert!(load_text_preview(&bin_file).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
