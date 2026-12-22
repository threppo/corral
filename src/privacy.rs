//! Privacy mode (privacy-mode-spec): names, icons and notes are drawn as bars and plain shapes while the screen
//! is shared. A masked text is a run of [`MARK`]s; `render` measures and draws such a run as one bar, so every
//! place that shows a name only has to pass it through [`mask`].

use crate::peek_keys::{Combo, Stored, decode_stored};
use crate::render::{Ctx, RectF, Rgba, TextStyle};

/// Unicode reserves this one for use inside a program: it never is part of a real name.
const MARK: char = '\u{FDD0}';
/// Width of the bar per mark, in em.
const MARK_EM: f32 = 0.62;

/// Ctrl + Alt + P
pub const DEFAULT_SHORTCUT: u32 = 12 << 16 | 0x50;
pub const SHORTCUTS: &[(&str, i64)] = &[
    ("Ctrl + Alt + P", DEFAULT_SHORTCUT as i64),
    ("Ctrl + Alt + H", 12 << 16 | 0x48),
    ("Ctrl + Alt + Shift + P", 14 << 16 | 0x50),
    ("Off", 0),
];

/// What stands in for `text`: nothing for nothing, else one of four lengths, so a list looks like a list and the
/// bar says next to nothing about the name.
pub fn mask(text: &str) -> String {
    if text.is_empty() { return String::new(); }
    let seed = text.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
    std::iter::repeat_n(MARK, 5 + (seed >> 3) as usize % 4).collect()
}

/// Width of the bar drawn for a masked text; `None` for ordinary text.
pub fn bar_width(text: &str, size_px: f32) -> Option<f32> {
    text.starts_with(MARK).then(|| text.chars().count() as f32 * MARK_EM * size_px)
}

/// The key combination of the stored shortcut.
pub fn shortcut(stored: u32) -> Option<Combo> {
    match decode_stored(stored) {
        Stored::Combo(c) => Some(c),
        _ => None,
    }
}

fn faded(c: Rgba, share: f32) -> Rgba {
    Rgba { a: (c.a as f32 * share).round() as u8, ..c }
}

/// The plain shape in place of an icon or a thumbnail. Only folder or file is told apart.
pub fn draw_icon(ctx: &Ctx, folder: bool, icon: RectF, text: &TextStyle) -> windows::core::Result<()> {
    let size = icon.right - icon.left;
    let inset = size * 0.06;
    let tile = RectF::new(icon.left + inset, icon.top + inset, icon.right - inset, icon.bottom - inset);
    let radius = size * 0.18;
    if let Some((shadow, ..)) = text.shadow { ctx.fill_rounded_rect(tile, radius, faded(shadow, 0.35))?; }
    ctx.fill_rounded_rect(tile, radius, faded(text.color, 0.16))?;
    ctx.stroke_rounded_rect(tile, radius, 1.0, faded(text.color, 0.30))?;
    let glyph = TextStyle {
        family: crate::glyphs::FLUENT,
        size_px: size * 0.44,
        weight: 400,
        color: faded(text.color, 0.65),
        align: crate::render::Align::Center,
        shadow: None,
    };
    ctx.draw_text(if folder { "\u{E8B7}" } else { "\u{E8A5}" }, tile, &glyph)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mask_keeps_no_part_of_the_name() {
        for name in ["Tax 2026.pdf", "a", "Żółta notatka.md", &"x".repeat(200)] {
            let masked = mask(name);
            assert!(masked.chars().all(|c| c == MARK) && (5..=8).contains(&masked.chars().count()), "{name}");
            assert_eq!(masked, mask(name), "it does not jump between two frames");
        }
        assert_eq!(mask(""), "");
    }

    #[test]
    fn only_a_masked_text_is_a_bar() {
        assert_eq!(bar_width("Plan.txt", 12.0), None);
        assert_eq!(bar_width("", 12.0), None);
        let bar = bar_width(&mask("Plan.txt"), 12.0).unwrap();
        assert!((37.0..60.0).contains(&bar), "{bar}");
        assert_eq!(crate::render::measure_text(&mask("Plan.txt"), "Segoe UI", 12.0, 400).unwrap().0, bar);
    }

    #[test]
    fn every_offered_shortcut_is_one_windows_can_hold() {
        for (label, stored) in SHORTCUTS {
            assert_eq!(shortcut(*stored as u32).map_or("Off".to_string(), crate::range_names::shortcut_label), *label);
        }
    }
}
