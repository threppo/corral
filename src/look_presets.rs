//! Curated one-click Look Presets and titlebar icon glyphs for Corral.

use crate::camouflage::BlendStyle;
use crate::finish::Finish;
use crate::settings::Settings;

/// Curated looks. Each is built around its own surface finish ([`Finish`]) and sets opacity, blur,
/// titlebar, outline and Camouflage to suit it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookPreset {
    AdaptiveGlass,
    FrostedDark,
    Aurora,
    QuietFade,
    ClearMinimal,
    HighLegibility,
}

/// `TransparencyFactor` counts how solid a Corral is (0 nearly clear, 1380 about half, 2000 opaque).
type Solidity = u32;

impl LookPreset {
    pub const ALL: [Self; 6] = [
        Self::AdaptiveGlass,
        Self::FrostedDark,
        Self::Aurora,
        Self::QuietFade,
        Self::ClearMinimal,
        Self::HighLegibility,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::AdaptiveGlass => crate::lang::tr("Adaptive Glass"),
            Self::FrostedDark => crate::lang::tr("Frosted Dark"),
            Self::Aurora => crate::lang::tr("Aurora"),
            Self::QuietFade => crate::lang::tr("Quiet Fade"),
            Self::ClearMinimal => crate::lang::tr("Clear Minimal"),
            Self::HighLegibility => crate::lang::tr("High Legibility"),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::AdaptiveGlass => crate::lang::tr("Softly blurred glass in the light of your wallpaper"),
            Self::FrostedDark => crate::lang::tr("Smoky frosted panes, lit from above"),
            Self::Aurora => crate::lang::tr("Dark panes with a glowing edge in your wallpaper's colors"),
            Self::QuietFade => crate::lang::tr("Muted icons on Corrals that melt into the wallpaper"),
            Self::ClearMinimal => crate::lang::tr("Just a fine outline, title on hover"),
            Self::HighLegibility => crate::lang::tr("Solid dark panels with crisp outlines"),
        }
    }

    /// Whether `settings` look exactly like this preset, so nothing was changed since.
    pub fn is_current(self, settings: &Settings) -> bool {
        let mut s = settings.clone();
        self.apply(&mut s);
        s == *settings
    }

    /// Apply this preset cleanly to `settings`.
    pub fn apply(self, s: &mut Settings) {
        s.text_color_auto = true;
        s.square_edges = false;
        s.outline = false;
        s.darken_titlebars = 0;
        s.label_mode = 2;
        s.desktop_blend_icons = false;
        s.desktop_blend_corral_backgrounds = false;
        let pane = |s: &mut Settings, finish: Finish, color: u32, solidity: Solidity, blur: f32| {
            s.surface_finish = finish.as_setting().into();
            s.color = color; // COLORREF 0x00BBGGRR
            s.transparency_factor = solidity;
            s.background_blur_enabled = blur > 0.0;
            if blur > 0.0 {
                s.background_blur_radius = blur;
            }
        };
        match self {
            Self::AdaptiveGlass => {
                pane(s, Finish::Glass, 0x0026_1A14, 1080, 76.0);
                s.desktop_blend_icons = true;
                s.desktop_blend_style = BlendStyle::AdaptiveGlass.as_setting().into();
                s.desktop_blend_icon_opacity = 64; // 25 %: icons take on the light, not the colour
                s.desktop_blend_corral_backgrounds = true;
                s.desktop_blend_color_on_mouseover = true;
            }
            Self::FrostedDark => {
                pane(s, Finish::Frost, 0x0021_1C1A, 1580, 120.0);
            }
            Self::Aurora => pane(s, Finish::Aurora, 0x001C_0F0C, 1600, 100.0),
            Self::QuietFade => {
                pane(s, Finish::Fade, 0x001A_1412, 900, 90.0);
                s.desktop_blend_icons = true;
                s.desktop_blend_style = BlendStyle::QuietFade.as_setting().into();
                s.desktop_blend_icon_opacity = 153; // 60 %
                s.desktop_blend_corral_backgrounds = true;
                s.desktop_blend_color_on_mouseover = true;
            }
            Self::ClearMinimal => {
                pane(s, Finish::Hairline, 0x0014_110E, 300, 0.0);
                s.label_mode = 1; // on hover
            }
            Self::HighLegibility => {
                pane(s, Finish::Flat, 0x0018_1311, 2000, 0.0);
                s.outline = true;
                s.darken_titlebars = 1;
            }
        }
    }

    /// Settings that still have exactly the look a preset gave them up to v0.7.0 get the look it gives now.
    pub fn renew(s: &mut Settings) {
        // color, solidity, blur, titlebar shade
        let old: [(Self, u32, Solidity, f32, u32); 6] = [
            (Self::AdaptiveGlass, 0x0020_1612, 360, 16.0, 0),
            (Self::FrostedDark, 0x0017_110E, 1520, 90.0, 1),
            (Self::Aurora, 0x0018_0C0A, 1640, 80.0, 0),
            (Self::QuietFade, 0x001A_1412, 560, 60.0, 0),
            (Self::ClearMinimal, 0x0014_110E, 60, 0.0, 0),
            (Self::HighLegibility, 0x0018_1311, 2000, 0.0, 2),
        ];
        for (preset, color, solidity, blur, shade) in old {
            let mut now = s.clone();
            preset.apply(&mut now);
            let mut was = now.clone();
            (was.color, was.transparency_factor, was.darken_titlebars) = (color, solidity, shade);
            if blur > 0.0 { was.background_blur_radius = blur; }
            // Quiet Fade had no say in this one.
            if preset == Self::QuietFade { was.desktop_blend_corral_backgrounds = s.desktop_blend_corral_backgrounds; }
            if was == *s { *s = now; return }
        }
    }

    /// Restore all appearance fields that any Look preset can modify from a saved snapshot.
    pub fn restore_fields(target: &mut Settings, saved: &Settings) {
        target.text_color_auto = saved.text_color_auto;
        target.square_edges = saved.square_edges;
        target.surface_finish = saved.surface_finish.clone();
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

/// Format a Corral's displayed title with an optional glyph prefix and optional item/todo count (after a
/// [`crate::group_paint::COUNT_MARK`], which the painter draws quieter). Intentionally untitled Corrals
/// (no title text and no glyph) stay empty so they do not sprout a bare number.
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
            out.push(crate::group_paint::COUNT_MARK);
            out.push_str(badge);
        }
    }
    out
}

#[cfg(test)]
mod sheet;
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
    fn only_the_applied_preset_is_current() {
        for preset in LookPreset::ALL {
            let mut s = Settings::default();
            preset.apply(&mut s);
            for other in LookPreset::ALL { assert_eq!(other.is_current(&s), other == preset, "{preset:?} {other:?}"); }
            s.outline = !s.outline;
            assert!(!preset.is_current(&s), "changed by hand");
        }
    }

    #[test]
    fn the_old_look_of_a_preset_becomes_the_new_one_and_own_looks_stay() {
        let mut old = Settings::default();
        LookPreset::AdaptiveGlass.apply(&mut old);
        (old.color, old.transparency_factor, old.background_blur_radius) = (0x0020_1612, 360, 16.0);
        let mut own = old.clone();
        own.transparency_factor = 380;
        LookPreset::renew(&mut old);
        assert!(LookPreset::AdaptiveGlass.is_current(&old));
        let before = own.clone();
        LookPreset::renew(&mut own);
        assert_eq!(own, before, "changed by hand");
        for preset in LookPreset::ALL {
            let mut s = Settings::default();
            preset.apply(&mut s);
            let new = s.clone();
            LookPreset::renew(&mut s);
            assert_eq!(s, new, "{preset:?}");
        }
        let mut plain = Settings::default();
        LookPreset::renew(&mut plain);
        assert_eq!(plain, Settings::default());
    }

    #[test]
    fn every_preset_does_what_its_name_says() {
        let of = |p: LookPreset| { let mut s = Settings::default(); p.apply(&mut s); s };
        let alpha = |p| crate::group_paint::see_through_alpha(of(p).transparency_factor as i64);
        assert_eq!(alpha(LookPreset::HighLegibility), 255, "nothing shows through behind the text");
        assert!(LookPreset::ALL.into_iter().all(|p| p == LookPreset::ClearMinimal || alpha(p) > alpha(LookPreset::ClearMinimal)));
        assert!(!of(LookPreset::ClearMinimal).background_blur_enabled);
        assert!(alpha(LookPreset::AdaptiveGlass) < 128, "more wallpaper than paint");
        assert!(of(LookPreset::AdaptiveGlass).background_blur_enabled);
        for (i, p) in LookPreset::ALL.into_iter().enumerate() {
            for q in &LookPreset::ALL[i + 1..] {
                assert_ne!(of(p).finish(), of(*q).finish(), "{p:?} and {q:?} share a finish");
            }
        }
    }

    #[test]
    fn title_formatting_combines_glyph_and_count_cleanly() {
        assert_eq!(format_title("Work", None, None), "Work");
        assert_eq!(format_title("Work", Some("star"), None), "★ Work");
        assert_eq!(format_title("Downloads", Some("inbox"), Some("14")), "↓ Downloads\u{1f}14");
        assert_eq!(format_title("Notes", None, Some("2 of 5")), "Notes\u{1f}2 of 5");
        assert_eq!(format_title("Work", Some("unknown"), None), "Work");
        assert_eq!(format_title("", None, Some("3")), "");
        assert_eq!(format_title("", Some("star"), Some("3")), "★\u{1f}3");
    }

    #[test]
    fn restore_fields_round_trips_every_preset() {
        let mut original = Settings::default();
        original.surface_finish = "frost".into();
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
            assert_eq!(s.surface_finish, original.surface_finish);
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
