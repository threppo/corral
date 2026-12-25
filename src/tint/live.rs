//! What a live wallpaper (Wallpaper Engine, Lively) really shows, read from the desktop window through Windows'
//! capture interface: Windows itself only knows a still picture, often another one. Only the wallpaper window is
//! read, never the windows or icons above it, and the picture stays in memory at a quarter of its size.
//!
//! Reading is cheap, painting every Corral again is not. So the glass follows the picture when it has clearly
//! changed ([`differs`]), not each of its movements, and a picture that changes all the time is asked less often.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Time between two looks at a live wallpaper, and how far it stretches while every look finds another picture.
pub const POLL: Duration = Duration::from_secs(5);
const LONGEST: Duration = Duration::from_secs(60);
/// How often to see whether a live wallpaper has started.
pub const HOST_POLL: Duration = Duration::from_secs(15);
/// The picture is kept at `1 / 2^MIP` of the desktop, the size the sharpest user needs.
const MIP: u32 = 2;
/// Misses in a row after which Corral stops trying and keeps the still picture.
const MAX_MISSES: u32 = 4;
/// Average change of a coarse cell (0..=255) that counts as another picture.
const CHANGE: f32 = 9.0;

/// The picture in use comes from the live wallpaper.
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn active() -> bool { ACTIVE.load(Ordering::Relaxed) }

/// One picture of the whole desktop.
#[derive(Debug)]
pub struct Frame {
    /// The desktop window in screen pixels.
    pub rect: [i32; 4],
    pub w: usize,
    pub h: usize,
    pub bgrx: Vec<u8>,
}

impl Frame {
    /// The part under `canvas` at `size`, averaged; `None` when the frame does not cover it.
    pub fn part(&self, canvas: [i32; 4], size: (usize, usize)) -> Option<Vec<u8>> {
        let (fw, fh) = ((self.rect[2] - self.rect[0]) as f64, (self.rect[3] - self.rect[1]) as f64);
        if canvas[0] < self.rect[0] || canvas[1] < self.rect[1] || canvas[2] > self.rect[2] || canvas[3] > self.rect[3] || fw < 1.0 || fh < 1.0 { return None }
        // Source range of each target pixel, along one axis.
        let spans = |from: i32, to: i32, origin: i32, full: f64, have: usize, want: usize| -> Vec<(usize, usize)> {
            let (at, len) = ((from - origin) as f64 / full * have as f64, (to - from) as f64 / full * have as f64);
            (0..want).map(|i| {
                let a = (at + len * i as f64 / want as f64) as usize;
                let b = (at + len * (i + 1) as f64 / want as f64).ceil() as usize;
                let a = a.min(have - 1);
                (a, b.clamp(a + 1, have))
            }).collect()
        };
        let xs = spans(canvas[0], canvas[2], self.rect[0], fw, self.w, size.0);
        let ys = spans(canvas[1], canvas[3], self.rect[1], fh, self.h, size.1);
        let mut out = Vec::with_capacity(size.0 * size.1 * 4);
        for &(y0, y1) in &ys {
            for &(x0, x1) in &xs {
                let mut sum = [0u32; 3];
                for y in y0..y1 {
                    for x in x0..x1 {
                        for (s, v) in sum.iter_mut().zip(&self.bgrx[(y * self.w + x) * 4..]) { *s += *v as u32; }
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u32;
                out.extend(sum.map(|s| ((s + n / 2) / n) as u8));
                out.push(255);
            }
        }
        Some(out)
    }

    fn coarse(&self) -> Option<Vec<u8>> { self.part(self.rect, (40, 23)) }
}

/// Whether `new` is another picture for a blurred pane, not only the same one in motion.
pub fn differs(old: &Frame, new: &Frame) -> bool {
    if old.rect != new.rect { return true }
    let (Some(a), Some(b)) = (old.coarse(), new.coarse()) else { return true };
    let sum: u32 = a.chunks_exact(4).zip(b.chunks_exact(4)).map(|(p, q)| (0..3).map(|c| p[c].abs_diff(q[c]) as u32).max().unwrap_or(0)).sum();
    sum as f32 / (a.len() / 4) as f32 > CHANGE
}

/// The live wallpaper as the wallpaper worker sees it.
#[derive(Default)]
pub struct Live {
    eye: Option<Eye>,
    frame: Option<Arc<Frame>>,
    stamp: u64,
    misses: u32,
    /// Looks in a row that found another picture.
    restless: u32,
}

impl Live {
    /// The picture in use and its number, while a live wallpaper runs.
    pub fn picture(&self) -> Option<(Arc<Frame>, u64)> { self.frame.clone().map(|f| (f, self.stamp)) }

    /// How long until the next look.
    pub fn pause(&self) -> Duration {
        if self.frame.is_none() { return HOST_POLL }
        (POLL * 2u32.pow(self.restless.saturating_sub(2).min(4))).min(LONGEST)
    }

    /// Look at the desktop; true when there is another picture to use.
    pub fn look(&mut self) -> bool {
        let host = if super::live_wallpaper_host() && self.misses < MAX_MISSES { host_window() } else { None };
        let Some(host) = host else {
            // Gone: the memory of the graphics device goes with it.
            self.eye = None;
            if !super::live_wallpaper_host() { self.misses = 0; }
            return self.take(None);
        };
        // A window in front of everything: nobody sees the glass, and a game must not feel this.
        if covered() && self.frame.is_some() { return false }
        match self.capture(host) {
            Some(frame) => {
                self.misses = 0;
                self.take(Some(frame))
            }
            None => {
                self.eye = None;
                self.misses += 1;
                if self.misses == MAX_MISSES { crate::app::log("live wallpaper: cannot be read; using the still picture"); return self.take(None) }
                false
            }
        }
    }

    fn capture(&mut self, host: isize) -> Option<Frame> {
        if self.eye.is_none() { self.eye = Eye::open().map_err(|e| crate::app::log(&format!("live wallpaper: {e}"))).ok(); }
        self.eye.as_ref()?.look(host).map_err(|e| crate::app::log(&format!("live wallpaper: {e}"))).ok()
    }

    /// Use `frame` when it is another picture.
    fn take(&mut self, frame: Option<Frame>) -> bool {
        let changed = match (&self.frame, &frame) {
            (Some(old), Some(new)) => differs(old, new),
            (None, None) => false,
            _ => true,
        };
        self.restless = if changed && self.frame.is_some() { self.restless + 1 } else { 0 };
        if changed {
            self.frame = frame.map(Arc::new);
            self.stamp += 1;
            ACTIVE.store(self.frame.is_some(), Ordering::Relaxed);
        }
        changed
    }
}

/// The top-level window that holds the wallpaper: `Progman`, or a `WorkerW` on older systems.
fn host_window() -> Option<isize> {
    use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, IsWindowVisible};
    let child = super::host::window()?;
    let root = unsafe { GetAncestor(windows::Win32::Foundation::HWND(child as *mut _), GA_ROOT) };
    (!root.0.is_null() && unsafe { IsWindowVisible(root) }.as_bool()).then_some(root.0 as isize)
}

/// The window in front fills its screen.
fn covered() -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowRect};
    unsafe {
        let front = GetForegroundWindow();
        if front.0.is_null() { return false }
        let mut class = [0u16; 32];
        let len = GetClassNameW(front, &mut class) as usize;
        let class = String::from_utf16_lossy(&class[..len.min(32)]);
        if class == "Progman" || class == "WorkerW" || class.starts_with("Corral") { return false }
        let (mut r, mut info) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
        if GetWindowRect(front, &mut r).is_err() || !GetMonitorInfoW(MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() { return false }
        let w = info.rcWork;
        r.left <= w.left && r.top <= w.top && r.right >= w.right && r.bottom >= w.bottom
    }
}

// ---- Windows' capture interface ------------------------------------------------------------------

use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureAccess, GraphicsCaptureAccessKind, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Security::Authorization::AppCapabilityAccess::AppCapabilityAccessStatus;
use windows::Win32::Foundation::{E_ACCESSDENIED, ERROR_TIMEOUT, HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{Error, Interface, Result};

/// A graphics device that can look at a window.
struct Eye {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt: IDirect3DDevice,
    items: IGraphicsCaptureItemInterop,
}

impl Eye {
    fn open() -> Result<Eye> {
        // Without this right Windows would draw a yellow frame around the desktop at each look.
        if GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless)?.get()? != AppCapabilityAccessStatus::Allowed {
            return Err(E_ACCESSDENIED.into());
        }
        let mut device = None;
        unsafe {
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, None)?;
            let device: ID3D11Device = device.ok_or_else(Error::empty)?;
            let winrt = CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)?.cast()?;
            Ok(Eye { context: device.GetImmediateContext()?, device, winrt, items: windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()? })
        }
    }

    fn look(&self, window: isize) -> Result<Frame> {
        let hwnd = HWND(window as *mut _);
        let mut r = RECT::default();
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut r)?; }
        let item: GraphicsCaptureItem = unsafe { self.items.CreateForWindow(hwnd)? };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&self.winrt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 1, item.Size()?)?;
        let session = pool.CreateCaptureSession(&item)?;
        let read = (|| {
            session.SetIsBorderRequired(false)?;
            session.SetIsCursorCaptureEnabled(false)?;
            session.StartCapture()?;
            let started = std::time::Instant::now();
            let frame = loop {
                if let Ok(frame) = pool.TryGetNextFrame() { break frame }
                if started.elapsed() > Duration::from_millis(400) { return Err(ERROR_TIMEOUT.to_hresult().into()) }
                std::thread::sleep(Duration::from_millis(4));
            };
            let picture: ID3D11Texture2D = unsafe { frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()? };
            self.shrink(&picture)
        })();
        let _ = session.Close();
        let _ = pool.Close();
        let (w, h, bgrx) = read?;
        Ok(Frame { rect: [r.left, r.top, r.right, r.bottom], w, h, bgrx })
    }

    /// The picture at `1 / 2^MIP`, scaled by the graphics card.
    fn shrink(&self, picture: &ID3D11Texture2D) -> Result<(usize, usize, Vec<u8>)> {
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            picture.GetDesc(&mut desc);
            let steps = D3D11_TEXTURE2D_DESC {
                MipLevels: MIP + 1, Usage: D3D11_USAGE_DEFAULT, CPUAccessFlags: 0,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32, ..desc
            };
            let mut chain = None;
            self.device.CreateTexture2D(&steps, None, Some(&mut chain))?;
            let chain = chain.ok_or_else(Error::empty)?;
            self.context.CopySubresourceRegion(&chain, 0, 0, 0, 0, picture, 0, None);
            let mut view = None;
            self.device.CreateShaderResourceView(&chain, None, Some(&mut view))?;
            self.context.GenerateMips(&view.ok_or_else(Error::empty)?);
            let (w, h) = ((desc.Width >> MIP).max(1), (desc.Height >> MIP).max(1));
            let read = D3D11_TEXTURE2D_DESC {
                Width: w, Height: h, MipLevels: 1, BindFlags: 0, MiscFlags: 0,
                Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..desc
            };
            let mut staging = None;
            self.device.CreateTexture2D(&read, None, Some(&mut staging))?;
            let staging = staging.ok_or_else(Error::empty)?;
            self.context.CopySubresourceRegion(&staging, 0, 0, 0, 0, &chain, MIP, None);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let line = w as usize * 4;
            let mut out = Vec::with_capacity(line * h as usize);
            for y in 0..h as usize {
                // SAFETY: the mapped picture has `h` rows of `RowPitch` bytes, each at least `line` long.
                out.extend_from_slice(std::slice::from_raw_parts((map.pData as *const u8).add(y * map.RowPitch as usize), line));
            }
            self.context.Unmap(&staging, 0);
            out.chunks_exact_mut(4).for_each(|p| p[3] = 255);
            Ok((w as usize, h as usize, out))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A desktop of two 400 x 200 screens side by side, one colour each.
    fn frame(left: u8, right: u8) -> Frame {
        let (w, h) = (200, 50);
        let bgrx = (0..w * h).flat_map(|i| { let v = if i % w < w / 2 { left } else { right }; [v, v, v, 255] }).collect();
        Frame { rect: [-400, 0, 400, 200], w, h, bgrx }
    }

    #[test]
    fn each_screen_gets_its_own_part() {
        let f = frame(10, 200);
        assert!(f.part([-400, 0, 0, 200], (33, 17)).unwrap().chunks_exact(4).all(|p| p == [10, 10, 10, 255]));
        assert!(f.part([0, 0, 400, 200], (100, 50)).unwrap().chunks_exact(4).all(|p| p == [200, 200, 200, 255]));
        assert_eq!(f.part([0, 0, 400, 200], (640, 400)).unwrap().len(), 640 * 400 * 4, "larger than the picture");
        assert!(f.part([0, 0, 500, 200], (10, 10)).is_none(), "a screen the picture does not reach");
    }

    #[test]
    fn only_a_clear_change_counts() {
        let a = frame(100, 100);
        assert!(!differs(&a, &frame(106, 94)), "movement");
        assert!(differs(&a, &frame(100, 130)), "half the desktop is lighter");
        let mut moved = frame(100, 100);
        moved.rect = [0, 0, 800, 200];
        assert!(differs(&a, &moved));
    }

    /// Looks at the real desktop: `cargo test real_desktop -- --ignored --nocapture` with a live wallpaper showing.
    #[test]
    #[ignore]
    fn real_desktop() {
        use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor};
        let host = super::super::host::probe().expect("a live wallpaper");
        let root = unsafe { GetAncestor(HWND(host as *mut _), GA_ROOT) }.0 as isize;
        let (eye, mut live) = (Eye::open().unwrap(), Live::default());
        for i in 0..std::env::var("LOOKS").map_or(8, |v| v.parse().unwrap()) {
            let started = std::time::Instant::now();
            let frame = eye.look(root).unwrap();
            let read = started.elapsed().as_micros() as f32 / 1000.0;
            let (rect, w, h) = (frame.rect, frame.w, frame.h);
            let changed = live.take(Some(frame));
            println!("{i}: {read:.1} ms, {rect:?} {w} x {h}, covered {}, another picture {changed}, next in {:?}", covered(), live.pause());
            std::thread::sleep(Duration::from_secs(3));
        }
    }

    #[test]
    fn a_restless_wallpaper_is_asked_less_often() {
        let mut live = Live::default();
        assert_eq!(live.pause(), HOST_POLL, "none running");
        assert!(live.take(Some(frame(0, 0))));
        assert!(!live.take(Some(frame(2, 2))));
        assert_eq!(live.pause(), POLL);
        let stamp = live.picture().unwrap().1;
        for i in 0..12u8 { assert!(live.take(Some(frame((i % 2) * 200, 100)))); }
        assert_eq!(live.pause(), LONGEST);
        assert_eq!(live.picture().unwrap().1, stamp + 12);
        assert!(!live.take(Some(frame(200, 100))));
        assert_eq!(live.pause(), POLL, "calm again");
        assert!(live.take(None) && live.picture().is_none(), "the wallpaper program was closed");
        assert!(!live.take(None));
    }
}
