//! Smart Folder Gate filters: read-only, non-destructive view filters per Gate.
//!
//! Filtering never moves, hides on disk, or deletes files; it only restricts which items from a
//! Gate's already-enumerated folder listing are displayed. Stored as an optional field on
//! `model::Group` so older layouts load unchanged.

use crate::shell::ShellItem;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// High-level file category filter for a Folder Gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterKind {
    Folders,
    Documents,
    Images,
    Media,
    Archives,
    Programs,
}

impl FilterKind {
    pub fn label(self) -> &'static str {
        match self {
            FilterKind::Folders => crate::lang::tr("Folders"),
            FilterKind::Documents => crate::lang::tr("Documents"),
            FilterKind::Images => crate::lang::tr("Images"),
            FilterKind::Media => crate::lang::tr("Audio & video"),
            FilterKind::Archives => crate::lang::tr("Archives"),
            FilterKind::Programs => crate::lang::tr("Programs & installers"),
        }
    }

    pub fn matches(self, item: &ShellItem) -> bool {
        if self == FilterKind::Folders {
            return item.is_folder && !item.is_link;
        }
        if item.is_folder && !item.is_link {
            return false;
        }
        let ext = Path::new(&item.parsing_name)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let Some(ext) = ext.as_deref() else {
            return false;
        };
        match self {
            FilterKind::Folders => false,
            FilterKind::Documents => matches!(
                ext,
                "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "markdown"
                    | "xls" | "xlsx" | "ods" | "csv" | "ppt" | "pptx" | "odp" | "epub"
            ),
            FilterKind::Images => matches!(
                ext,
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico"
                    | "tif" | "tiff" | "heic" | "avif" | "psd" | "raw" | "cr2" | "nef"
            ),
            FilterKind::Media => matches!(
                ext,
                "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "wma" | "opus"
                    | "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "m4v"
            ),
            FilterKind::Archives => matches!(
                ext,
                "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "iso" | "cab"
            ),
            FilterKind::Programs => matches!(
                ext,
                "exe" | "msi" | "msix" | "appx" | "bat" | "cmd" | "ps1" | "lnk" | "url" | "appref-ms"
            ),
        }
    }
}

/// Optional read-only filter attached to a Folder Gate.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateFilter {
    /// Only show items modified within the last `N` days (1, 7, 30, etc.).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recent_days: Option<u32>,
    /// Only show items matching this category.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<FilterKind>,
}

impl GateFilter {
    pub fn is_active(&self) -> bool {
        self.recent_days.is_some_and(|d| d > 0) || self.kind.is_some()
    }

    /// Normalize an empty filter to `None` so JSON omits it cleanly.
    pub fn normalized(self) -> Option<Self> {
        let recent_days = self.recent_days.filter(|d| *d > 0);
        let f = Self { recent_days, kind: self.kind };
        f.is_active().then_some(f)
    }

    pub fn matches(&self, item: &ShellItem, now_unix: i64) -> bool {
        if let Some(kind) = self.kind {
            if !kind.matches(item) {
                return false;
            }
        }
        if let Some(days) = self.recent_days.filter(|d| *d > 0) {
            let cutoff = now_unix.saturating_sub(i64::from(days).saturating_mul(86_400));
            let Some(modified) = item.modified_unix else {
                return false;
            };
            if modified < cutoff {
                return false;
            }
        }
        true
    }

    /// Short human-readable summary for the pinned Gate filter bar.
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(kind) = self.kind {
            parts.push(kind.label().to_string());
        }
        if let Some(days) = self.recent_days.filter(|d| *d > 0) {
            parts.push(match days {
                1 => crate::lang::tr("Last 24 hours").into(),
                7 => crate::lang::tr("Last 7 days").into(),
                30 => crate::lang::tr("Last 30 days").into(),
                n => crate::trf!("Last {} days", n),
            });
        }
        parts.join(" · ")
    }
}

/// Current Unix timestamp in seconds (best effort; 0 on pre-epoch clock).
pub fn now_unix_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, is_folder: bool, modified_unix: Option<i64>) -> ShellItem {
        let display = path.rsplit(['\\', '/']).next().unwrap_or(path).to_string();
        ShellItem {
            parsing_name: path.into(),
            display_name: display,
            is_folder,
            is_link: path.to_ascii_lowercase().ends_with(".lnk"),
            attributes: 0,
            modified_unix,
            size: Some(1024),
        }
    }

    #[test]
    fn kind_filters_classify_common_extensions_and_folders() {
        let now = 1_700_000_000;
        let pdf = item(r"C:\Downloads\spec.PDF", false, Some(now));
        let png = item(r"C:\Downloads\photo.png", false, Some(now));
        let zip = item(r"C:\Downloads\pack.7z", false, Some(now));
        let exe = item(r"C:\Downloads\setup.msi", false, Some(now));
        let mp4 = item(r"C:\Downloads\clip.mp4", false, Some(now));
        let dir = item(r"C:\Downloads\Projects", true, Some(now));

        assert!(FilterKind::Documents.matches(&pdf));
        assert!(!FilterKind::Documents.matches(&png));
        assert!(FilterKind::Images.matches(&png));
        assert!(FilterKind::Archives.matches(&zip));
        assert!(FilterKind::Programs.matches(&exe));
        assert!(FilterKind::Media.matches(&mp4));
        assert!(FilterKind::Folders.matches(&dir));
        assert!(!FilterKind::Documents.matches(&dir));
    }

    #[test]
    fn recent_days_and_combined_filters_respect_cutoff_and_missing_dates() {
        let now = 1_700_000_000;
        let fresh = item(r"C:\Downloads\today.pdf", false, Some(now - 3600));
        let old = item(r"C:\Downloads\old.pdf", false, Some(now - 10 * 86_400));
        let no_date = item(r"C:\Downloads\nodate.pdf", false, None);
        let fresh_img = item(r"C:\Downloads\today.png", false, Some(now - 3600));

        let f = GateFilter { recent_days: Some(7), kind: Some(FilterKind::Documents) };
        assert!(f.is_active());
        assert!(f.matches(&fresh, now));
        assert!(!f.matches(&old, now));
        assert!(!f.matches(&no_date, now));
        assert!(!f.matches(&fresh_img, now));
        assert_eq!(f.summary(), "Documents · Last 7 days");
    }

    #[test]
    fn empty_or_zero_filter_normalizes_to_none_and_roundtrips_json() {
        assert_eq!(GateFilter::default().normalized(), None);
        assert_eq!(GateFilter { recent_days: Some(0), kind: None }.normalized(), None);
        let f = GateFilter { recent_days: Some(7), kind: Some(FilterKind::Images) };
        let json = serde_json::to_string(&f).unwrap();
        let back: GateFilter = serde_json::from_str(&json).unwrap();
        assert_eq!(back, f);
    }
}
