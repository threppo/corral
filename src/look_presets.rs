//! Curated one-click Look Presets and titlebar icon glyphs for Corral.

use crate::camouflage::BlendStyle;
use crate::settings::Settings;

/// Curated look presets that configure opacity, blur, titlebar behavior, outline, and Camouflage
/// in a single step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookPreset {
    FrostedDark,
    ClearMinimal,
    AdaptiveGlass,
    QuietFade,
    HighLegibility,
}

impl LookPreset {
    pub const ALL: [Self; 5] = [
        Self::FrostedDark,
        Self::ClearMinimal,
        Self::AdaptiveGlass,
        Self::QuietFade,
        Self::HighLegibility,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::FrostedDark => "Frosted Dark",
            Self::ClearMinimal => "Clear Minimal",
            Self::AdaptiveGlass => "Adaptive Glass",
            Self::QuietFade => "Quiet Fade",
            Self::HighLegibility => "High Legibility",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::FrostedDark => "Dark frosted glass, soft blur, crisp icons",
            Self::ClearMinimal => "Ultra-clear Corrals, hover titlebar, Quiet fade",
            Self::AdaptiveGlass => "Blurred glass with wallpaper-harmonized icons",
            Self::QuietFade => "Calm desaturated icons with gentle opacity",
            Self::HighLegibility => "High-contrast dark panels with outline and no blur",
        }
    }

    /// Apply this preset cleanly to `settings`.
    pub fn apply(self, s: &mut Settings) {
        s.text_color_auto = true;
        s.square_edges = false;
        match self {
            Self::FrostedDark => {
                s.color = 0x0017_110E; // #0E1117 (COLORREF 0x00BBGGRR)
                s.transparency_factor = 1180;
                s.background_blur_enabled = true;
                s.background_blur_radius = 60.0;
                s.outline = false;
                s.darken_titlebars = 1;
                s.label_mode = 2;
                s.desktop_blend_icons = false;
                s.desktop_blend_corral_backgrounds = false;
            }
            Self::ClearMinimal => {
                s.color = 0x0014_110E;
                s.transparency_factor = 1780;
                s.background_blur_enabled = true;
                s.background_blur_radius = 24.0;
                s.outline = false;
                s.darken_titlebars = 0;
                s.label_mode = 1; // On hover
                s.desktop_blend_icons = true;
                s.desktop_blend_style = BlendStyle::QuietFade.as_setting().into();
                s.desktop_blend_icon_opacity = 153;
                s.desktop_blend_corral_backgrounds = false;
                s.desktop_blend_color_on_mouseover = true;
            }
            Self::AdaptiveGlass => {
                s.color = 0x0014_0E0B;
                s.transparency_factor = 1280;
                s.background_blur_enabled = true;
                s.background_blur_radius = 60.0;
                s.outline = false;
                s.darken_titlebars = 1;
                s.label_mode = 2;
                s.desktop_blend_icons = true;
                s.desktop_blend_style = BlendStyle::AdaptiveGlass.as_setting().into();
                s.desktop_blend_icon_opacity = 166; // ~65%
                s.desktop_blend_corral_backgrounds = true;
                s.desktop_blend_color_on_mouseover = true;
            }
            Self::QuietFade => {
                s.color = 0x001A_1412;
                s.transparency_factor = 1420;
                s.background_blur_enabled = true;
                s.background_blur_radius = 36.0;
                s.outline = false;
                s.darken_titlebars = 1;
                s.label_mode = 2;
                s.desktop_blend_icons = true;
                s.desktop_blend_style = BlendStyle::QuietFade.as_setting().into();
                s.desktop_blend_icon_opacity = 153; // 60%
                s.desktop_blend_corral_backgrounds = false;
                s.desktop_blend_color_on_mouseover = true;
            }
            Self::HighLegibility => {
                s.color = 0x0022_1B18;
                s.transparency_factor = 520;
                s.background_blur_enabled = false;
                s.outline = true;
                s.darken_titlebars = 2;
                s.label_mode = 2;
                s.desktop_blend_icons = false;
                s.desktop_blend_corral_backgrounds = false;
            }
        }
    }

    /// Restore all appearance fields that any Look preset can modify from a saved snapshot.
    pub fn restore_fields(target: &mut Settings, saved: &Settings) {
        target.text_color_auto = saved.text_color_auto;
        target.square_edges = saved.square_edges;
        target.color = saved.color;
        target.transparency_factor = saved.transparency_factor;
        target.background_blur_enabled = saved.background_blur_enabled;
        target.background_blur_radius = saved.background_blur_radius;
        target.outline = saved.outline;
        target.darken_titlebars = saved.darken_titlebars;
        target.label_mode = saved.label_mode;
        target.desktop_blend_icons = saved.desktop_blend_icons;
        target.desktop_blend_style = saved.desktop_blend_style.clone();
        target.desktop_blend_icon_opacity = saved.desktop_blend_icon_opacity;
        target.desktop_blend_corral_backgrounds = saved.desktop_blend_corral_backgrounds;
        target.desktop_blend_color_on_mouseover = saved.desktop_blend_color_on_mouseover;
    }
}

/// Optional per-Corral titlebar glyph presets (key, menu label, crisp Unicode prefix symbol).
pub const TITLE_GLYPHS: [(&str, &str, &str); 8] = [
    ("folder", "Folder", "▣"),
    ("code", "Code", "⌘"),
    ("games", "Games", "▶"),
    ("inbox", "Inbox", "↓"),
    ("star", "Star", "★"),
    ("notes", "Notes", "✎"),
    ("tools", "Tools", "⚙"),
    ("work", "Work", "◈"),
];

pub fn title_glyph_symbol(key: Option<&str>) -> Option<&'static str> {
    let k = key?;
    TITLE_GLYPHS
        .iter()
        .find(|(id, _, _)| id.eq_ignore_ascii_case(k))
        .map(|(_, _, sym)| *sym)
}

/// Format a Corral's displayed title with an optional glyph prefix and optional item/todo count.
/// Intentionally untitled Corrals (no title text and no glyph) stay empty so they do not sprout a
/// bare `(N)` badge.
pub fn format_title(base: &str, glyph_key: Option<&str>, count_badge: Option<&str>) -> String {
    let mut out = String::new();
    if let Some(sym) = title_glyph_symbol(glyph_key) {
        out.push_str(sym);
        if !base.is_empty() {
            out.push(' ');
        }
    }
    out.push_str(base);
    if let Some(badge) = count_badge {
        if !out.is_empty() {
            out.push(' ');
            out.push('(');
            out.push_str(badge);
            out.push(')');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_presets_apply_clean_valid_settings() {
        for preset in LookPreset::ALL {
            let mut s = Settings::default();
            preset.apply(&mut s);
            assert!(s.text_color_auto);
            assert!(s.transparency_factor <= 2000);
            if s.background_blur_enabled {
                assert!(s.background_blur_radius > 0.0 && s.background_blur_radius <= 255.0);
            }
        }
        let mut glass = Settings::default();
        LookPreset::AdaptiveGlass.apply(&mut glass);
        assert!(glass.desktop_blend_icons && glass.desktop_blend_corral_backgrounds);
        assert_eq!(glass.blend_style(), BlendStyle::AdaptiveGlass);

        let mut quiet = Settings::default();
        LookPreset::QuietFade.apply(&mut quiet);
        assert!(quiet.desktop_blend_icons);
        assert_eq!(quiet.blend_style(), BlendStyle::QuietFade);
    }

    #[test]
    fn title_formatting_combines_glyph_and_count_cleanly() {
        assert_eq!(format_title("Work", None, None), "Work");
        assert_eq!(format_title("Work", Some("star"), None), "★ Work");
        assert_eq!(format_title("Downloads", Some("inbox"), Some("14")), "↓ Downloads (14)");
        assert_eq!(format_title("Notes", None, Some("2/5")), "Notes (2/5)");
        assert_eq!(format_title("Work", Some("unknown"), None), "Work");
        assert_eq!(format_title("", None, Some("3")), "");
        assert_eq!(format_title("", Some("star"), Some("3")), "★ (3)");
    }

    #[test]
    fn restore_fields_round_trips_every_preset() {
        let mut original = Settings::default();
        original.color = 0x0011_2233;
        original.transparency_factor = 777;
        original.background_blur_enabled = false;
        original.background_blur_radius = 42.0;
        original.outline = true;
        original.darken_titlebars = 2;
        original.label_mode = 0;
        original.square_edges = true;
        original.text_color_auto = false;
        original.desktop_blend_icons = true;
        original.desktop_blend_style = BlendStyle::QuietFade.as_setting().into();
        original.desktop_blend_icon_opacity = 180;
        original.desktop_blend_corral_backgrounds = true;
        original.desktop_blend_color_on_mouseover = false;
        original.snap_padding = 19;

        for preset in LookPreset::ALL {
            let mut s = original.clone();
            preset.apply(&mut s);
            s.snap_padding = 25; // unrelated user setting changed after preset
            LookPreset::restore_fields(&mut s, &original);
            assert_eq!(s.color, original.color);
            assert_eq!(s.transparency_factor, original.transparency_factor);
            assert_eq!(s.background_blur_enabled, original.background_blur_enabled);
            assert_eq!(s.background_blur_radius, original.background_blur_radius);
            assert_eq!(s.outline, original.outline);
            assert_eq!(s.darken_titlebars, original.darken_titlebars);
            assert_eq!(s.label_mode, original.label_mode);
            assert_eq!(s.square_edges, original.square_edges);
            assert_eq!(s.text_color_auto, original.text_color_auto);
            assert_eq!(s.desktop_blend_icons, original.desktop_blend_icons);
            assert_eq!(s.desktop_blend_style, original.desktop_blend_style);
            assert_eq!(s.desktop_blend_icon_opacity, original.desktop_blend_icon_opacity);
            assert_eq!(s.desktop_blend_corral_backgrounds, original.desktop_blend_corral_backgrounds);
            assert_eq!(s.desktop_blend_color_on_mouseover, original.desktop_blend_color_on_mouseover);
            assert_eq!(s.snap_padding, 25, "restore_fields must not clobber unrelated settings");
        }
    }
}
