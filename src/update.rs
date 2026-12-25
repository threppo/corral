//! Check for updates and install one (install-update-spec 2). Goes online only from a click in Settings > About.

use crate::instance;
use serde::Deserialize;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
use windows::core::{HSTRING, PCWSTR, w};

pub const PROJECT: &str = "https://github.com/threppo/corral";
const RELEASES: &str = "https://api.github.com/repos/threppo/corral/releases?per_page=30";
const DOWNLOADS: &str = "https://github.com/threppo/corral/releases/download/";
const NOTES: &str = "https://github.com/threppo/corral/releases/tag/";
/// About twelve times today's program; more than that is not Corral.
const MAX_DOWNLOAD: u64 = 64 * 1024 * 1024;
const OFFLINE: &str = "Couldn't reach GitHub. Check your internet connection and try again.";

/// The row on Settings > About.
pub const ROW: &str = "Updates";

type Version = (u32, u32, u32);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    version: Version,
    url: String,
    size: u64,
    sha256: [u8; 32],
}
impl Release {
    pub fn page(&self) -> String {
        format!("{NOTES}{}", self.tag)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Checking,
    Current,
    Available(Release),
    Downloading(String, u8),
    Installing(String),
    Failed(String),
}
static STATE: Mutex<State> = Mutex::new(State::Idle);

pub fn state() -> State {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
fn set(state: State, window: isize) {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = state;
    unsafe { let _ = PostMessageW(HWND(window as *mut _), crate::settings_ui::WM_UPDATE_STATE, WPARAM(0), LPARAM(0)); }
}

impl State {
    pub fn text(&self) -> String {
        match self {
            State::Idle => crate::lang::tr("Corral looks for a new version only when you ask.").into(),
            State::Checking => crate::lang::tr("Asking GitHub…").into(),
            State::Current => crate::trf!("You have the newest version, {}.", env!("CARGO_PKG_VERSION")),
            State::Available(r) => crate::trf!("{} is available. You have {}.", r.tag, env!("CARGO_PKG_VERSION")),
            State::Downloading(tag, percent) => crate::trf!("Downloading {}: {} %", tag, percent),
            State::Installing(tag) => crate::trf!("Installing {}. Corral restarts in a moment.", tag),
            State::Failed(why) => why.clone(),
        }
    }
    pub fn button(&self) -> &'static str {
        if matches!(self, State::Available(_)) { crate::lang::tr("Update…") } else { crate::lang::tr("Check for updates") }
    }
    pub fn busy(&self) -> bool {
        matches!(self, State::Checking | State::Downloading(..) | State::Installing(_))
    }
}

/// `v0.6.0-alpha` -> 0, 6, 0. The program does not know its own suffix, so two builds of one number count as the same.
fn version(tag: &str) -> Option<Version> {
    let mut parts = tag.trim_start_matches('v').split(['-', '+']).next()?.split('.').map(|n| n.parse().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

fn sha256(data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    // a failure leaves zeros, which match no release
    let _ = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    out
}

fn digest(text: &str) -> Option<[u8; 32]> {
    let hex = text.strip_prefix("sha256:")?;
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (byte, pair) in out.iter_mut().zip(hex.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// The newest usable release in GitHub's list (install-update-spec 2.1).
fn newest(json: &[u8]) -> Result<Option<Release>, String> {
    #[derive(Deserialize)]
    struct Listed {
        tag_name: String,
        #[serde(default)]
        draft: bool,
        #[serde(default)]
        assets: Vec<Asset>,
    }
    #[derive(Deserialize)]
    struct Asset {
        name: String,
        size: u64,
        digest: Option<String>,
        browser_download_url: String,
    }
    let list: Vec<Listed> = serde_json::from_slice(json).map_err(|_| crate::lang::tr("GitHub's answer could not be read. Try again later.").to_string())?;
    Ok(list.into_iter().filter(|r| !r.draft).filter_map(|r| {
        // the tag becomes part of an address
        if !r.tag_name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')) {
            return None;
        }
        let version = version(&r.tag_name)?;
        let file = r.assets.into_iter().find(|a| a.name == "corral.exe")?;
        if !file.browser_download_url.starts_with(DOWNLOADS) || file.size == 0 || file.size > MAX_DOWNLOAD {
            return None;
        }
        Some(Release { version, url: file.browser_download_url, size: file.size, sha256: digest(file.digest.as_deref()?)?, tag: r.tag_name })
    }).max_by_key(|r| r.version))
}

struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { let _ = WinHttpCloseHandle(self.0); }
    }
}
fn opened(raw: *mut c_void) -> Result<Handle, String> {
    if raw.is_null() { Err(crate::lang::tr(OFFLINE).into()) } else { Ok(Handle(raw)) }
}

/// One GET over https. Windows checks the certificate and refuses a redirect to plain http.
fn get(url: &str, max: u64, mut progress: impl FnMut(u64)) -> Result<Vec<u8>, String> {
    let (host, path) = url.strip_prefix("https://").and_then(|u| u.split_once('/')).ok_or("not a secure address")?;
    unsafe {
        let session = opened(WinHttpOpen(w!("Corral"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 20_000, 20_000);
        let connection = opened(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let request = opened(WinHttpOpenRequest(connection.0, w!("GET"), &HSTRING::from(format!("/{path}")), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(|_| crate::lang::tr(OFFLINE))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|_| crate::lang::tr(OFFLINE))?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some((&raw mut status).cast()), &mut size, std::ptr::null_mut()).map_err(|_| crate::lang::tr(OFFLINE))?;
        if status != 200 {
            return Err(crate::trf!("GitHub isn't answering right now (error {}). Try again later.", status));
        }
        let mut data = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0u32;
            WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read).map_err(|_| crate::lang::tr("The download was cut off. Nothing changed; try again."))?;
            if read == 0 {
                return Ok(data);
            }
            data.extend_from_slice(&chunk[..read as usize]);
            if data.len() as u64 > max {
                return Err(crate::lang::tr("The file on GitHub is larger than expected. Nothing changed.").into());
            }
            progress(data.len() as u64);
        }
    }
}

/// Ask GitHub, on a thread; `window` hears about every change.
pub fn check(window: HWND) {
    if state().busy() {
        return;
    }
    let window = window.0 as isize;
    set(State::Checking, window);
    std::thread::spawn(move || {
        let next = match get(RELEASES, 4 * 1024 * 1024, |_| {}).and_then(|json| newest(&json)) {
            Ok(Some(release)) if Some(release.version) > version(env!("CARGO_PKG_VERSION")) => State::Available(release),
            Ok(_) => State::Current,
            Err(why) => State::Failed(why),
        };
        set(next, window);
    });
}

/// A developer's build is never replaced by a release.
pub fn replaces_itself(exe: &Path) -> bool {
    let path = exe.to_string_lossy().to_lowercase().replace('/', "\\");
    !path.contains("\\target\\")
}

/// Download and install `release`, on a thread. On success the new Settings window opens and `window` closes.
pub fn install(window: HWND, release: Release, layout: PathBuf, settings: PathBuf) {
    if state().busy() {
        return;
    }
    let window = window.0 as isize;
    set(State::Downloading(release.tag.clone(), 0), window);
    std::thread::spawn(move || {
        let run = || -> Result<(), String> {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let mut last = 0;
            let data = get(&release.url, release.size, |done| {
                let percent = (done * 100 / release.size) as u8;
                if percent != last {
                    last = percent;
                    set(State::Downloading(release.tag.clone(), percent), window);
                }
            })?;
            let new = store(&exe, &data, &release)?;
            set(State::Installing(release.tag.clone()), window);
            let result = replace(&exe, &new, &layout, &settings);
            let _ = std::fs::remove_file(&new); // still there only after a failure
            result?;
            let page = std::process::Command::new(&exe).arg("--settings").arg("--settings-path").arg(&settings)
                .arg("--layout").arg(&layout).args(["--page", crate::lang::tr("About")]).spawn();
            if let Ok(child) = page {
                unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(child.id()); }
            }
            set(State::Idle, window); // the window stays open while it is installing
            unsafe { let _ = PostMessageW(HWND(window as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0)); }
            Ok(())
        };
        if let Err(why) = run() {
            set(State::Failed(why), window);
        }
    });
}

/// Check the download and put it beside the program.
fn store(exe: &Path, data: &[u8], release: &Release) -> Result<PathBuf, String> {
    if data.len() as u64 != release.size || sha256(data) != release.sha256 || !data.starts_with(b"MZ") {
        return Err(crate::lang::tr("The download doesn't match what GitHub lists, so it was thrown away. Nothing changed.").into());
    }
    let new = exe.with_file_name("corral-update.exe");
    std::fs::write(&new, data).map_err(|e| crate::trf!("Couldn't save the download beside Corral: {}", e))?;
    // antivirus may empty or take a file it has just seen
    if std::fs::read(&new).is_ok_and(|on_disk| sha256(&on_disk) == release.sha256) {
        Ok(new)
    } else {
        let _ = std::fs::remove_file(&new);
        Err(crate::lang::tr("The download changed after it was saved, maybe because of antivirus software. Nothing changed.").into())
    }
}

/// Swap the program and start it as it ran before; back to the old one if it does not come up.
pub fn replace(exe: &Path, new: &Path, layout: &Path, settings: &Path) -> Result<(), String> {
    let was = instance::quit(exe)?;
    let restart = |why: String| -> String {
        match instance::start(exe, was, layout, settings) {
            Ok(_) => why,
            Err(e) => crate::trf!("{} Corral couldn't be started again: {}", why, e),
        }
    };
    let copies = keep_files(&[layout, settings]).map_err(|e| restart(crate::trf!("Couldn't copy your Corrals and settings first: {}. Nothing changed.", e)))?;
    let previous = exe.with_file_name("corral-previous.exe");
    swap(exe, new, &previous).map_err(|e| restart(crate::trf!("Couldn't replace the program: {}. You still have the old version.", e)))?;
    let mut child = match instance::start(exe, was, layout, settings) {
        Ok(None) => return Ok(()),
        Ok(Some(child)) => Some(child),
        Err(_) => None, // Windows refuses to run it
    };
    if child.as_mut().is_some_and(instance::settled) {
        return Ok(());
    }
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
        let _ = instance::quit(exe); // its watchdog
    }
    for (copy, original) in &copies {
        let _ = std::fs::copy(copy, original);
    }
    std::fs::rename(exe, new).and_then(|_| std::fs::rename(&previous, exe))
        .map_err(|e| crate::trf!("The new version didn't start, and the old one couldn't be put back: {}. It is saved as {}.", e, previous.display()))?;
    Err(restart(crate::lang::tr("The new version didn't start, so Corral went back to the old one.").into()))
}

fn swap(exe: &Path, new: &Path, previous: &Path) -> std::io::Result<()> {
    std::fs::rename(exe, previous)?;
    std::fs::rename(new, exe).inspect_err(|_| {
        let _ = std::fs::rename(previous, exe);
    })
}

/// Copy the files that exist to `before-update` beside each; the last update's copies only.
fn keep_files(files: &[&Path]) -> std::io::Result<Vec<(PathBuf, PathBuf)>> {
    let mut copies = Vec::new();
    for file in files.iter().filter(|f| f.exists()) {
        let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else { continue };
        let folder = folder.join("before-update");
        std::fs::create_dir_all(&folder)?;
        let copy = folder.join(name);
        std::fs::copy(file, &copy)?;
        copies.push((copy, file.to_path_buf()));
    }
    Ok(copies)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(tag: &str, extra: &str, file: &str) -> String {
        format!(r#"{{"tag_name":"{tag}","prerelease":true{extra},"assets":[{file}]}}"#)
    }
    fn file(tag: &str) -> String {
        format!(r#"{{"name":"corral.exe","size":5,"digest":"sha256:{}","browser_download_url":"{DOWNLOADS}{tag}/corral.exe"}}"#, "0a".repeat(32))
    }
    fn pick(list: &[String]) -> Option<String> {
        newest(format!("[{}]", list.join(",")).as_bytes()).unwrap().map(|r| r.tag)
    }

    #[test]
    fn tags_are_compared_as_numbers() {
        assert_eq!(version("v0.6.0-alpha"), Some((0, 6, 0)));
        assert_eq!(version("0.10.2"), Some((0, 10, 2)));
        assert!(version("v0.10.0-alpha") > version("v0.9.9"));
        for bad in ["", "v1", "v1.2", "v1.2.3.4", "nightly", "v1.x.3"] {
            assert_eq!(version(bad), None, "{bad}");
        }
        assert!(version(env!("CARGO_PKG_VERSION")).is_some());
    }

    #[test]
    fn the_highest_usable_release_wins() {
        let ok = |t: &str| listed(t, "", &file(t));
        assert_eq!(pick(&[ok("v0.9.0-alpha"), ok("v0.10.0-alpha"), ok("v0.2.0")]).as_deref(), Some("v0.10.0-alpha"));
        let unusable = [
            listed("v9.0.0", r#","draft":true"#, &file("v9.0.0")),
            listed("v9.0.1", "", ""),
            listed("v9.0.2", "", &file("v9.0.2").replace("corral.exe\",\"size", "other.exe\",\"size")),
            listed("v9.0.3", "", &file("v9.0.3").replace("github.com/threppo", "example.com/threppo")),
            listed("v9.0.4", "", &file("v9.0.4").replace("sha256:", "md5:")),
            listed("v9.0.5", "", &file("v9.0.5").replace("\"size\":5", "\"size\":999999999")),
            listed("v9.0.6/../x", "", &file("v9.0.6")),
        ];
        for one in &unusable {
            assert_eq!(pick(&[one.clone(), ok("v0.1.0")]).as_deref(), Some("v0.1.0"), "{one}");
        }
        assert_eq!(pick(&[]), None);
        assert!(newest(b"<html>").is_err());
        assert!(newest(br#"{"message":"rate limit"}"#).is_err());
    }

    #[test]
    fn a_download_is_kept_only_when_it_matches() {
        let dir = std::env::temp_dir().join(format!("corral-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("corral.exe");
        let data = b"MZ program";
        let release = |size, sha256| Release { tag: "v9.0.0".into(), version: (9, 0, 0), url: String::new(), size, sha256 };
        let right = sha256(data);
        assert_eq!(right[..4], digest(&format!("sha256:{}", right.iter().map(|b| format!("{b:02x}")).collect::<String>())).unwrap()[..4]);
        assert_eq!(sha256(b"")[..4], [0xe3, 0xb0, 0xc4, 0x42], "the known value for nothing");
        assert!(store(&exe, data, &release(11, right)).is_err(), "size");
        assert!(store(&exe, data, &release(10, [1; 32])).is_err(), "checksum");
        assert!(store(&exe, b"<html>no>", &release(9, sha256(b"<html>no>"))).is_err(), "not a program");
        assert!(!dir.join("corral-update.exe").exists());
        let new = store(&exe, data, &release(10, right)).unwrap();
        assert_eq!(std::fs::read(&new).unwrap(), data);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn swapping_keeps_the_old_program_and_undoes_a_half_done_swap() {
        let dir = std::env::temp_dir().join(format!("corral-swap-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (exe, new, previous) = (dir.join("corral.exe"), dir.join("corral-update.exe"), dir.join("corral-previous.exe"));
        std::fs::write(&exe, "one").unwrap();
        assert!(swap(&exe, &new, &previous).is_err(), "there is no new program");
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "one");
        std::fs::write(&previous, "zero").unwrap();
        std::fs::write(&new, "two").unwrap();
        swap(&exe, &new, &previous).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "two");
        assert_eq!(std::fs::read_to_string(&previous).unwrap(), "one");
        assert!(!new.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_update_while_corral_is_closed_only_swaps_the_program() {
        let dir = std::env::temp_dir().join(format!("corral-replace-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (exe, new, layout) = (dir.join("corral.exe"), dir.join("corral-update.exe"), dir.join("layout.json"));
        std::fs::write(&exe, "one").unwrap();
        std::fs::write(&new, "two").unwrap();
        std::fs::write(&layout, "{}").unwrap();
        replace(&exe, &new, &layout, &dir.join("settings.json")).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "two");
        assert_eq!(std::fs::read_to_string(dir.join("before-update").join("layout.json")).unwrap(), "{}");
        assert!(!dir.join("before-update").join("settings.json").exists(), "there was none");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_developers_build_stays() {
        assert!(!replaces_itself(Path::new(r"C:\code\corral\target\release\corral.exe")));
        assert!(!replaces_itself(Path::new("C:/code/corral/Target/release/corral.exe")));
        assert!(replaces_itself(Path::new(r"C:\Apps\Corral\corral.exe")));
    }

    #[test]
    fn every_state_says_something_and_only_an_offer_changes_the_button() {
        let release = Release { tag: "v9.0.0".into(), version: (9, 0, 0), url: String::new(), size: 1, sha256: [0; 32] };
        assert_eq!(release.page(), "https://github.com/threppo/corral/releases/tag/v9.0.0");
        assert_eq!(State::Available(release.clone()).button(), "Update…");
        assert!(State::Available(release).text().contains("v9.0.0"));
        for s in [State::Idle, State::Checking, State::Current, State::Downloading("v9".into(), 4), State::Installing("v9".into()), State::Failed("No.".into())] {
            assert!(!s.text().is_empty());
            assert_eq!(s.button(), "Check for updates");
        }
    }

    /// Goes online: `cargo test --offline real_list -- --ignored`.
    #[test]
    #[ignore]
    fn the_real_list_has_a_usable_release_and_its_file_matches() {
        let release = newest(&get(RELEASES, 4 * 1024 * 1024, |_| {}).unwrap()).unwrap().unwrap();
        let data = get(&release.url, release.size, |_| {}).unwrap();
        assert_eq!((data.len() as u64, sha256(&data)), (release.size, release.sha256));
        assert!(get(&release.url, 1000, |_| {}).unwrap_err().contains("larger than expected"));
        assert_eq!(get("https://no-such-host.invalid/x", 1000, |_| {}).unwrap_err(), OFFLINE);
        assert!(get("https://api.github.com/repos/threppo/corral/no-such-page", 1000, |_| {}).unwrap_err().contains("404"));
        assert!(get("http://api.github.com/", 1000, |_| {}).is_err(), "never without encryption");
    }
}
