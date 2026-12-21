//! Surface finishes: what a Corral's body is made of. A finish changes how the wallpaper shows through
//! (the [`Lens`], read by `tint::composite`) and adds light on top of the fills ([`Finish::paint_light`]),
//! before icons and text. `Flat` does neither, so it draws the same pixels as before finishes existed.
//!
//! Pure pixel code: premultiplied BGRA in, premultiplied BGRA out, no window and no wallpaper access.

use crate::camouflage::{self, Rgb};
use crate::geometry::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Finish {
    /// A plain fill.
    #[default]
    Flat,
    /// Clear glass with a thick polished edge: the wallpaper bends at the rim and keeps its colour.
    Glass,
    /// Heavy frosted pane: lit along the top edge, smoky towards the bottom.
    Frost,
    /// Only a fine edge, no pane.
    Hairline,
    /// The body dissolves towards the bottom.
    Fade,
    /// A glowing edge in the wallpaper's own colours.
    Aurora,
}

impl Finish {
    pub const ALL: [Self; 6] = [Self::Flat, Self::Glass, Self::Frost, Self::Hairline, Self::Fade, Self::Aurora];

    pub fn as_setting(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::Glass => "glass",
            Self::Frost => "frost",
            Self::Hairline => "hairline",
            Self::Fade => "fade",
            Self::Aurora => "aurora",
        }
    }

    /// Unknown values (a newer or edited settings file) are plain.
    pub fn from_setting(value: &str) -> Self {
        Self::ALL.into_iter().find(|f| f.as_setting().eq_ignore_ascii_case(value.trim())).unwrap_or_default()
    }

    pub fn index(self) -> i64 {
        Self::ALL.iter().position(|f| *f == self).unwrap_or(0) as i64
    }

    pub fn from_index(index: i64) -> Self {
        usize::try_from(index).ok().and_then(|i| Self::ALL.get(i).copied()).unwrap_or_default()
    }

    /// How the blurred wallpaper is seen through this finish; `None` shows it as it is. `ink` is the
    /// Corral's text colour, which glass keeps readable.
    pub fn lens(self, shapes: &[Shape], dpi: u32, ink: Rgb) -> Option<Lens<'_>> {
        let s = dpi as f32 / 96.0;
        Some(match self {
            Self::Glass => Lens { shapes, band: 20.0 * s, bend: 64.0 * s, dispersion: 0.14, saturation: 1.5, gain: 1.08, lift: 6.0,
                ink: Some(if ink.iter().map(|c| *c as u32).sum::<u32>() > 384 { Ink::Light } else { Ink::Dark }) },
            Self::Frost => Lens { shapes, band: 0.0, bend: 0.0, dispersion: 0.0, saturation: 1.7, gain: 1.12, lift: 0.0, ink: None },
            Self::Aurora => Lens { shapes, band: 0.0, bend: 0.0, dispersion: 0.0, saturation: 1.8, gain: 1.0, lift: 0.0, ink: None },
            Self::Flat | Self::Hairline | Self::Fade => return None,
        })
    }
}

/// One rounded shape of a Corral: its body, or a title bar standing apart from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub rect: Rect,
    /// `[tl, tr, br, bl]`.
    pub radii: [f32; 4],
    /// 0..1: how much of its light shows (a title bar that appears on hover).
    pub shown: f32,
    /// A title bar: it is lit, but it never dissolves.
    pub title: bool,
}

/// Depth inside a shape and the outward direction of the nearest edge.
#[derive(Clone, Copy, Debug)]
struct Edge {
    depth: f32,
    normal: (f32, f32),
}

impl Shape {
    fn contains(&self, x: i32, y: i32) -> bool {
        self.rect.contains(x, y)
    }

    /// Signed distance to the rounded edge at a pixel centre (positive inside). `soften` raises the corner
    /// radius, so a wide band turns around a corner instead of creasing along its diagonal.
    fn edge(&self, x: i32, y: i32, soften: f32) -> Edge {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        let (hw, hh) = (self.rect.width() as f32 / 2.0, self.rect.height() as f32 / 2.0);
        let (dx, dy) = (px - (self.rect.left as f32 + hw), py - (self.rect.top as f32 + hh));
        let corner = match (dx < 0.0, dy < 0.0) { (true, true) => 0, (false, true) => 1, (false, false) => 2, (true, false) => 3 };
        let r = self.radii[corner].max(soften).min(hw.min(hh));
        let (qx, qy) = (dx.abs() - hw + r, dy.abs() - hh + r);
        let (sx, sy) = (dx.signum(), dy.signum());
        if qx > 0.0 && qy > 0.0 {
            let len = qx.hypot(qy).max(1e-3);
            Edge { depth: r - len, normal: (sx * qx / len, sy * qy / len) }
        } else if qx > qy {
            Edge { depth: r - qx, normal: (sx, 0.0) }
        } else {
            Edge { depth: r - qy, normal: (0.0, sy) }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ink { Light, Dark }

/// How a finish bends and colours the wallpaper behind it.
#[derive(Clone, Copy, Debug)]
pub struct Lens<'a> {
    shapes: &'a [Shape],
    /// Width of the polished edge in pixels, and how far it bends the picture.
    band: f32,
    bend: f32,
    /// How much further blue bends than red: a trace of colour in the edge.
    dispersion: f32,
    saturation: f32,
    gain: f32,
    /// Added to every channel (0..255).
    lift: f32,
    /// Text the glass adapts to: it dims glare behind light text and lifts shadows behind dark text.
    ink: Option<Ink>,
}

impl Lens<'_> {
    /// Offset of the sampled wallpaper point for the surface pixel `(x, y)`, or `None` away from the edge.
    pub fn bend_at(&self, x: i32, y: i32) -> Option<(f32, f32)> {
        if self.band <= 0.0 { return None }
        let shape = self.shapes.iter().find(|s| s.contains(x, y))?;
        let r = &shape.rect;
        // A title bar is thin: its two edges share the height.
        let band = self.band.min(r.height().min(r.width()) as f32 * 0.42);
        let near = (x - r.left).min(r.right - 1 - x).min(y - r.top).min(r.bottom - 1 - y) as f32;
        if near >= band { return None }
        let e = shape.edge(x, y, band);
        if e.depth >= band { return None }
        // The profile of a rounded bevel: steep at the very edge, flat where it meets the pane.
        let t = 1.0 - (e.depth.max(0.0) / band);
        let amount = self.bend * (band / self.band) * (1.0 - (1.0 - t * t).max(0.0).sqrt());
        Some((-e.normal.0 * amount, -e.normal.1 * amount))
    }

    /// Relative bend of red, green and blue.
    pub fn spread(&self) -> [f32; 3] {
        [1.0 - self.dispersion, 1.0, 1.0 + self.dispersion]
    }

    /// The wallpaper colour (RGB, 0..255) as the finish shows it.
    pub fn grade(&self, c: [f32; 3]) -> [f32; 3] {
        let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let target = match self.ink {
            Some(Ink::Light) if luma > 100.0 => 100.0 + (luma - 100.0) * 0.30,
            Some(Ink::Dark) if luma < 165.0 => 165.0 - (165.0 - luma) * 0.40,
            _ => luma,
        };
        // Glare keeps its hue: dimming scales the colour, lifting adds light to it.
        let dim = if luma > 0.0 { (target / luma).min(1.0) } else { 1.0 };
        c.map(|v| ((target + (v - luma) * dim * self.saturation) * self.gain + self.lift).clamp(0.0, 255.0))
    }
}

/// Two vivid colours that belong to the wallpaper behind a Corral: its strongest hue, and the hue furthest
/// from it that the picture really has (a neighbouring hue when there is only one). A grey picture gives
/// a cool default pair.
pub fn accents(samples: &[Rgb]) -> [Rgb; 2] {
    let labs: Vec<[f32; 3]> = samples.iter().map(|c| camouflage::rgb_to_lab(*c)).collect();
    let chroma = |c: &[f32; 3]| c[1].hypot(c[2]);
    // Each hue is strongest at its own lightness (blue is dark, yellow light): take the most colourful one.
    let vivid = |hue: f32| (0..6).map(|i| camouflage::lab_to_rgb_gamut([0.64 + 0.04 * i as f32, 0.24 * hue.cos(), 0.24 * hue.sin()]))
        .max_by(|a, b| chroma(&camouflage::rgb_to_lab(*a)).total_cmp(&chroma(&camouflage::rgb_to_lab(*b)))).unwrap_or(WHITE);
    let Some(first) = labs.iter().max_by(|a, b| chroma(a).total_cmp(&chroma(b))).filter(|c| chroma(c) > 0.025) else {
        return [vivid(4.0), vivid(5.4)];
    };
    let hue = first[2].atan2(first[1]);
    let apart = |c: &[f32; 3]| {
        let d = (c[2].atan2(c[1]) - hue).rem_euclid(std::f32::consts::TAU);
        d.min(std::f32::consts::TAU - d)
    };
    let second = labs.iter().filter(|c| chroma(c) > 0.35 * chroma(first)).max_by(|a, b| apart(a).total_cmp(&apart(b)))
        .filter(|c| apart(c) > 0.5).map_or(hue + 1.1, |c| c[2].atan2(c[1]));
    [vivid(hue), vivid(second)]
}

/// Runs a per-pixel pass over horizontal bands of a BGRA surface, on several threads once the surface is big
/// enough to be worth it. `pass(pixels, mask, first_row, rows)` must only depend on its own rows.
pub fn in_bands(pixels: &mut [u8], mask: &[u8], w: usize, h: usize, pass: impl Fn(&mut [u8], &[u8], usize, usize) + Sync) {
    /// Below this a pass takes less time than starting threads.
    const MIN_BAND_PIXELS: usize = 40_000;
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 6);
    let bands = (w * h / MIN_BAND_PIXELS).clamp(1, cores);
    let rows = h.div_ceil(bands).max(1);
    let stride = w * 4;
    if bands == 1 || stride == 0 { return pass(pixels, mask, 0, h) }
    std::thread::scope(|scope| {
        for (n, (px, m)) in pixels[..stride * h].chunks_mut(stride * rows).zip(mask[..stride * h].chunks(stride * rows)).enumerate() {
            let pass = &pass;
            scope.spawn(move || pass(px, m, n * rows, px.len() / stride));
        }
    });
}

/// What the light pass needs besides the pixels.
pub struct Light<'a> {
    pub shapes: &'a [Shape],
    pub dpi: u32,
    /// The Corral's own fade, 0..255.
    pub fade: u8,
    pub accents: [Rgb; 2],
    /// The Corral's text colour: a line that must show on this wallpaper uses it.
    pub ink: Rgb,
}

/// `color` at `alpha` (0..1) over a premultiplied BGRA pixel.
fn over(p: &mut [u8], color: Rgb, alpha: f32) {
    if alpha <= 0.0 { return }
    let a = alpha.min(1.0);
    for (slot, c) in [(0, color[2]), (1, color[1]), (2, color[0]), (3, 255)] {
        p[slot] = (p[slot] as f32 * (1.0 - a) + c as f32 * a + 0.5) as u8;
    }
}

const WHITE: Rgb = [255; 3];
const BLACK: Rgb = [0; 3];

impl Finish {
    /// Adds the finish's light to a painted Corral surface (`pixels`, `w x h` premultiplied BGRA) inside
    /// `mask`'s coverage. Runs after the fills and the wallpaper, before icons and text.
    pub fn paint_light(self, pixels: &mut [u8], mask: &[u8], w: usize, h: usize, light: &Light) {
        if self == Self::Flat || light.fade == 0 || pixels.len() < w * h * 4 || mask.len() < w * h * 4 { return }
        in_bands(pixels, mask, w, h, |px, m, first, rows| self.light_band(px, m, w, first, rows, light));
    }

    /// The rows `first..first + rows` of [`Self::paint_light`]; the buffers start at row `first`.
    fn light_band(self, pixels: &mut [u8], mask: &[u8], w: usize, first: usize, rows: usize, light: &Light) {
        let s = light.dpi as f32 / 96.0;
        let fade = light.fade as f32 / 255.0;
        for shape in light.shapes {
            let r = shape.rect;
            let height = r.height().max(1) as f32;
            for y in r.top.max(first as i32)..r.bottom.min((first + rows) as i32) {
                let from_top = (y - r.top) as f32 + 0.5;
                let v = from_top / height;
                // Inside the pane, below the light from above, most finishes add nothing.
                let reach = self.reach(s);
                let quiet = match self {
                    Self::Glass => from_top >= self.sheen_px(s, height),
                    Self::Hairline => !shape.title,
                    Self::Aurora => true,
                    _ => false,
                } && (y - r.top) as f32 >= reach && (r.bottom - 1 - y) as f32 >= reach;
                let inner = (r.left + reach.ceil() as i32)..(r.right - reach.ceil() as i32);
                let mut next = r.left.max(0);
                while next < r.right.min(w as i32) {
                    let x = next;
                    next += 1;
                    if quiet && inner.contains(&x) {
                        next = inner.end;
                        continue;
                    }
                    let i = ((y as usize - first) * w + x as usize) * 4;
                    if self == Self::Hairline && shape.title && shape.shown < 1.0 {
                        // No pane, so nothing is left of a title bar while it is hidden.
                        scale(&mut pixels[i..i + 4], shape.shown);
                    }
                    let cover = mask[i + 3] as f32 / 255.0 * fade * shape.shown;
                    if self == Self::Fade {
                        if !shape.title { dissolve(&mut pixels[i..i + 4], v); }
                        continue;
                    }
                    if cover <= 0.0 { continue }
                    let u = (x - r.left) as f32 / r.width().max(1) as f32;
                    self.light_pixel(&mut pixels[i..i + 4], shape, (x, y), (u, v), from_top, s, cover, light);
                }
            }
        }
    }

    /// Reach of the widest edge effect in pixels; further in, only the pane's own gradient is left.
    fn reach(self, s: f32) -> f32 {
        s * match self { Self::Aurora => 34.0, Self::Glass => 18.0, _ => 3.0 }
    }

    /// How far the light from above falls down a glass pane.
    fn sheen_px(self, s: f32, height: f32) -> f32 {
        (90.0 * s).min(height * 0.6)
    }

    #[allow(clippy::too_many_arguments)]
    fn light_pixel(self, p: &mut [u8], shape: &Shape, (x, y): (i32, i32), (u, v): (f32, f32), from_top: f32, s: f32, cover: f32, light: &Light) {
        let reach = self.reach(s);
        let r = &shape.rect;
        let near = (x - r.left).min(r.right - 1 - x).min(y - r.top).min(r.bottom - 1 - y) as f32;
        let edge = (near < reach).then(|| shape.edge(x, y, 0.0));
        // A line of `width` px along the edge, antialiased inwards.
        let line = |e: &Edge, width: f32| (width - e.depth + 0.5).clamp(0.0, 1.0);
        match self {
            Self::Glass => {
                // Soft light falling on the pane from above.
                let sheen = (1.0 - from_top / self.sheen_px(s, r.height() as f32)).max(0.0);
                over(p, WHITE, 0.17 * sheen * sheen * cover);
                let Some(e) = edge else { return };
                // Lit from the top left; the light leaves through the opposite corner.
                let facing = e.normal.0 * -0.50 + e.normal.1 * -0.866;
                let spec = if facing > 0.0 { facing.powf(1.6) } else { 0.55 * (-facing).powf(2.4) };
                // The highlight runs out along the edges instead of framing the pane evenly.
                let along = if e.normal.1 < 0.0 { 1.0 - 0.55 * u } else if e.normal.1 > 0.0 { 0.35 + 0.65 * u } else if e.normal.0 < 0.0 { 1.0 - 0.7 * v } else { 0.4 + 0.6 * v };
                let depth = e.depth.max(0.0) / s;
                over(p, WHITE, (0.03 + 0.26 * spec * along) * (-depth / 4.0).exp() * cover);
                over(p, WHITE, (0.16 + 0.80 * spec * along) * line(&e, 1.1 * s) * cover);
            }
            Self::Frost => {
                if !shape.title { over(p, BLACK, 0.26 * v * v * cover); }
                let sheen = (1.0 - from_top / (46.0 * s)).max(0.0);
                over(p, WHITE, 0.085 * sheen * cover);
                if let Some(e) = edge {
                    let up = (-e.normal.1).max(0.0);
                    over(p, WHITE, (0.07 + 0.33 * up) * line(&e, 1.0 * s.max(1.0)) * cover);
                }
            }
            Self::Hairline => {
                if let Some(e) = edge {
                    over(p, light.ink, (0.60 - 0.25 * v) * line(&e, 1.0 * s.max(1.0)) * cover);
                }
            }
            Self::Aurora => {
                let Some(e) = edge else { return };
                // The two colours run across the diagonal.
                let t = (0.62 * u + 0.38 * if shape.title { 0.0 } else { v }).clamp(0.0, 1.0);
                let t = t * t * (3.0 - 2.0 * t);
                let c: Rgb = std::array::from_fn(|i| (light.accents[0][i] as f32 + (light.accents[1][i] as f32 - light.accents[0][i] as f32) * t) as u8);
                let depth = e.depth.max(0.0) / s;
                over(p, c, 0.46 * (-depth / 7.5).exp() * cover);
                over(p, std::array::from_fn(|i| c[i].saturating_add((255 - c[i]) / 4)), 0.95 * line(&e, 1.5 * s) * cover);
            }
            Self::Flat | Self::Fade => {}
        }
    }
}

/// Share of the body left at the bottom edge of a dissolving Corral, so it can still be seen and grabbed.
const FADE_FLOOR: f32 = 0.16;

fn dissolve(p: &mut [u8], v: f32) {
    let t = ((v - 0.18) / 0.82).clamp(0.0, 1.0);
    scale(p, 1.0 - (1.0 - FADE_FLOOR) * (t * t * (3.0 - 2.0 * t)));
}

/// Makes a premultiplied pixel more transparent, but never so much that clicks fall through a layered window.
fn scale(p: &mut [u8], keep: f32) {
    let alpha = p[3];
    for c in p.iter_mut() { *c = (*c as f32 * keep + 0.5) as u8; }
    if alpha > 0 { p[3] = p[3].max(1); }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(w: i32, h: i32) -> Shape {
        Shape { rect: Rect::new(0, 0, w, h), radii: [12.0; 4], shown: 1.0, title: false }
    }

    #[test]
    fn settings_round_trip_and_unknown_values_are_plain() {
        for (i, f) in Finish::ALL.into_iter().enumerate() {
            assert_eq!(Finish::from_setting(f.as_setting()), f);
            assert_eq!(Finish::from_index(f.index()), f);
            assert_eq!(f.index(), i as i64);
        }
        assert_eq!(Finish::from_setting("velvet"), Finish::Flat);
        assert_eq!(Finish::from_index(-1), Finish::Flat);
        assert_eq!(Finish::from_index(99), Finish::Flat);
    }

    #[test]
    fn flat_changes_nothing_and_every_other_finish_stays_premultiplied() {
        let (w, h) = (120usize, 80usize);
        let before: Vec<u8> = (0..w * h).flat_map(|_| [20, 30, 40, 90]).collect();
        let mask = vec![255u8; w * h * 4];
        let shapes = [pane(w as i32, h as i32)];
        for finish in Finish::ALL {
            let mut px = before.clone();
            finish.paint_light(&mut px, &mask, w, h, &Light { shapes: &shapes, dpi: 144, fade: 255, accents: [[90, 220, 255], [255, 80, 200]], ink: WHITE });
            assert_eq!(px == before, finish == Finish::Flat, "{finish:?}");
            assert!(px.chunks_exact(4).all(|p| p[3] > 0 && p[..3].iter().all(|c| *c <= p[3])), "{finish:?}");
        }
    }

    #[test]
    fn a_surface_split_over_threads_gets_the_same_pixels() {
        let (w, h) = (700usize, 500usize);
        let before: Vec<u8> = (0..w * h).flat_map(|i| [(i % 90) as u8, (i / 7 % 90) as u8, 40, 90]).collect();
        let mask = vec![255u8; w * h * 4];
        let shapes = [pane(w as i32, h as i32)];
        for finish in Finish::ALL.into_iter().filter(|f| *f != Finish::Flat) {
            let light = Light { shapes: &shapes, dpi: 144, fade: 255, accents: [[90, 220, 255], [255, 80, 200]], ink: WHITE };
            let (mut split, mut whole) = (before.clone(), before.clone());
            finish.paint_light(&mut split, &mask, w, h, &light);
            finish.light_band(&mut whole, &mask, w, 0, h, &light);
            assert!(split == whole, "{finish:?}");
        }
    }

    #[test]
    fn light_stays_inside_the_mask_and_follows_the_fade() {
        let (w, h) = (60usize, 40usize);
        let shapes = [pane(w as i32, h as i32)];
        for finish in Finish::ALL {
            let light = |fade| Light { shapes: &shapes, dpi: 96, fade, accents: [[0, 200, 255]; 2], ink: WHITE };
            let mut px = vec![0u8; w * h * 4];
            finish.paint_light(&mut px, &vec![0u8; w * h * 4], w, h, &light(255));
            assert!(px.iter().all(|v| *v == 0), "{finish:?} outside its shape");
            finish.paint_light(&mut px, &vec![255u8; w * h * 4], w, h, &light(0));
            assert!(px.iter().all(|v| *v == 0), "{finish:?} on a fully faded Corral");
        }
    }

    #[test]
    fn glass_bends_inwards_at_the_rim_only() {
        let shapes = [pane(400, 300)];
        let lens = Finish::Glass.lens(&shapes, 96, WHITE).unwrap();
        let left = lens.bend_at(0, 150).unwrap();
        assert!(left.0 > 10.0 && left.1 == 0.0, "{left:?}");
        assert!(lens.bend_at(399, 150).unwrap().0 < -10.0);
        assert!(lens.bend_at(6, 150).unwrap().0 < left.0, "weaker further in");
        assert!(lens.bend_at(200, 150).is_none());
        assert!(lens.bend_at(500, 150).is_none(), "outside every shape");
        assert!(Finish::Flat.lens(&shapes, 96, WHITE).is_none());
    }

    #[test]
    fn grading_keeps_greys_grey_and_makes_colours_stronger() {
        let shapes = [pane(10, 10)];
        let lens = Finish::Frost.lens(&shapes, 96, WHITE).unwrap();
        let g = lens.grade([100.0; 3]);
        assert!((g[0] - g[2]).abs() < 0.01);
        let c = lens.grade([60.0, 90.0, 160.0]);
        assert!(c[2] - c[0] > 100.0 * 0.96);
        assert!(lens.grade([255.0, 0.0, 255.0]).iter().all(|v| (0.0..=255.0).contains(v)));
    }

    #[test]
    fn glass_adapts_to_its_text() {
        let shapes = [pane(10, 10)];
        let light = Finish::Glass.lens(&shapes, 96, WHITE).unwrap();
        let dark = Finish::Glass.lens(&shapes, 96, [27, 29, 34]).unwrap();
        assert!(light.grade([255.0; 3])[0] < 170.0, "glare is dimmed behind light text");
        assert!(dark.grade([0.0; 3])[0] > 95.0, "shadows are lifted behind dark text");
        for lens in [light, dark] {
            let ramp: Vec<f32> = (0..=255).map(|v| lens.grade([v as f32; 3])[1]).collect();
            assert!(ramp.windows(2).all(|w| w[1] >= w[0]), "no inverted tones");
        }
    }

    #[test]
    fn accents_come_from_the_wallpaper_and_differ() {
        let blue = accents(&[[20, 40, 160]; 16]);
        assert!(blue[0][2] > blue[0][0], "{blue:?}");
        assert_ne!(blue[0], blue[1]);
        let mut two = [[20, 40, 160]; 16];
        two[9] = [170, 60, 30];
        let two = accents(&two);
        assert!(two.iter().any(|c| c[0] > c[2]) && two.iter().any(|c| c[2] > c[0]), "both hues are used: {two:?}");
        assert_ne!(accents(&[[128; 3]])[0], accents(&[[128; 3]])[1]);
        assert_eq!(accents(&[]), accents(&[[128; 3]]));
    }

    #[test]
    fn a_dissolving_body_keeps_its_top_and_stays_clickable() {
        let (w, h) = (4usize, 100usize);
        let mut px: Vec<u8> = (0..w * h).flat_map(|_| [10, 10, 10, 200]).collect();
        let shapes = [Shape { radii: [0.0; 4], ..pane(w as i32, h as i32) }];
        Finish::Fade.paint_light(&mut px, &vec![255; w * h * 4], w, h, &Light { shapes: &shapes, dpi: 96, fade: 255, accents: [[0; 3]; 2], ink: WHITE });
        let a = |y: usize| px[(y * w) * 4 + 3];
        assert_eq!(a(0), 200);
        assert!(a(99) >= 1 && a(99) < 40, "{}", a(99));
        assert!((1..h).all(|y| a(y) <= a(y - 1)));
    }
}
