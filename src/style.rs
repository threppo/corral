//! Visual constants (DIPs at 96 DPI). Every value carries its provenance; `PROVISIONAL` values are
//! placeholders until measured.

use crate::render::Rgba;

pub const TITLE_FONT_PX: f32 = 15.0;
/// Desktop icon edge in DIPs when the desktop's own size is unknown: Windows' medium icons
/// (grid-snapping-spec 2.2). The grid itself comes from `icon_metrics::cell_metrics`, never from a constant here.
pub const ICON_PX: i32 = 48;
pub const LABEL_FONT_PX: f32 = 12.0;
pub const LABEL_TEXT: Rgba = Rgba::new(255, 255, 255, 255);
pub const LABEL_SHADOW: Rgba = Rgba::new(0, 0, 0, 200);
/// Rubber band used while drawing a new group. PROVISIONAL.
pub const BAND_FILL: Rgba = Rgba::new(0, 120, 215, 60);
pub const BAND_BORDER: Rgba = Rgba::new(0, 120, 215, 220);
pub const FONT: &str = "Segoe UI";
/// Corner of the plate behind a selected or hovered item (DIPs).
pub const PLATE_RADIUS: f32 = 8.0;

/// Why an item has a plate behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plate {
    Selected,
    /// The pointer is over it.
    Hot,
    /// The keyboard is on it without selecting it.
    Focus,
}

impl Plate {
    /// Fill and ring, in the colour of the text on that Corral, so it shows on dark and on light ones.
    pub fn colors(self, ink: Rgba) -> (Rgba, Rgba) {
        let (fill, ring) = match self { Self::Selected => (38, 56), Self::Hot => (18, 0), Self::Focus => (10, 120) };
        (Rgba { a: fill, ..ink }, Rgba { a: ring, ..ink })
    }
}

/// The plate of a loose icon lies on the bare wallpaper: a grey that shows on a white and on a black one.
pub const LOOSE_FILL: Rgba = Rgba::new(150, 156, 168, 84);
pub const LOOSE_RING: Rgba = Rgba::new(255, 255, 255, 96);
/// The line that shows where a dragged item will go.
pub const INSERTION: Rgba = Rgba::new(255, 255, 255, 190);
