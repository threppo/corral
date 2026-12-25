//! The folder that holds Corral's settings, layout, backups and logs (install-update-spec 5).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// A folder of this name beside the program makes it portable: everything Corral keeps is in there.
pub const PORTABLE: &str = "corral-data";

fn portable_beside(exe: &Path) -> Option<PathBuf> {
    Some(exe.with_file_name(PORTABLE)).filter(|folder| folder.is_dir())
}

/// Decided once: a folder that appears or goes while Corral runs must not split its files over two places.
fn portable_folder() -> Option<&'static Path> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER.get_or_init(|| std::env::current_exe().ok().and_then(|exe| portable_beside(&exe))).as_deref()
}

pub fn is_portable() -> bool {
    portable_folder().is_some()
}

/// `%APPDATA%\Corral` (the Temp folder without APPDATA): where an installed Corral keeps its files.
pub fn user_folder() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Corral")
}

/// The folder the Corral at `exe` uses.
pub fn folder_of(exe: &Path) -> PathBuf {
    portable_beside(exe).unwrap_or_else(user_folder)
}

pub fn folder() -> PathBuf {
    portable_folder().map_or_else(user_folder, Path::to_path_buf)
}

/// `%LOCALAPPDATA%\Corral\logs`, or in the portable folder.
pub fn log_folder() -> Option<PathBuf> {
    match portable_folder() {
        Some(folder) => Some(folder.join("logs")),
        None => std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("Corral").join("logs")),
    }
}

/// "Version 0.7.0", or "Version 0.7.0, portable".
pub fn version() -> &'static str {
    static TEXT: [std::sync::OnceLock<String>; 2] = [const { std::sync::OnceLock::new() }; 2];
    TEXT[usize::from(crate::lang::polish())].get_or_init(|| {
        let portable = if is_portable() { crate::lang::tr(", portable") } else { "" };
        format!("{}{}{portable}", crate::lang::tr("Version "), env!("CARGO_PKG_VERSION"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_folder_beside_the_program_makes_it_portable() {
        let dir = std::env::temp_dir().join(format!("corral-home-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("corral.exe");
        assert_eq!(portable_beside(&exe), None);
        std::fs::write(dir.join(PORTABLE), "a file").unwrap();
        assert_eq!(portable_beside(&exe), None);
        std::fs::remove_file(dir.join(PORTABLE)).unwrap();
        std::fs::create_dir(dir.join(PORTABLE)).unwrap();
        assert_eq!(portable_beside(&exe), Some(dir.join(PORTABLE)));
        assert_eq!(folder_of(&exe), dir.join(PORTABLE));
        assert_eq!(folder_of(&dir.join("elsewhere").join("corral.exe")), user_folder());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn without_that_folder_the_files_stay_where_they_were() {
        assert!(!is_portable(), "the test program has no {PORTABLE} folder beside it");
        assert_eq!(folder(), user_folder());
        assert!(folder().ends_with("Corral"));
        assert_eq!(version(), concat!("Version ", env!("CARGO_PKG_VERSION")));
    }
}
