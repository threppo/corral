//! The soft shadow a Corral casts on the wallpaper: a wide faint one below it and a tight one along its edge.
//! Only outside the pane, so a see-through Corral stays as clear as it was. Pure pixel code.

use crate::finish::Finish;

/// What a shadow looks like; equal values give the same picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cast {
    /// The pane, in pixels.
    pub width: i32,
    pub height: i32,
    pub radius: f32,
    pub dpi: u32,
    /// 0 none, 255 full.
    pub strength: u8,
}

/// Of the wide shadow and of the edge: blur, drop (DIPs) and opacity.
const WIDE: (f32, f32, f32) = (13.0, 9.0, 0.42);
const EDGE: (f32, f32, f32) = (1.6, 1.0, 0.34);
/// Room around the pane.
const MARGIN: f32 = 44.0;

/// How strong the shadow of a Corral is: a nearly clear pane casts a faint one, a dissolving one none.
pub fn strength(finish: Finish, fill_alpha: u8, blurred: bool) -> u8 {
    match finish {
        Finish::Fade => 0,
        _ if blurred => 255,
        _ => ((fill_alpha as i32 - 10) * 255 / 120).clamp(0, 255) as u8,
    }
}

/// Integral of a Gaussian from minus infinity to `x` standard deviations (0..1).
fn cumulative(x: f32) -> f32 {
    let t = 1.0 / (1.0 + 0.3275911 * x.abs() / std::f32::consts::SQRT_2);
    let z = x / std::f32::consts::SQRT_2;
    let tail = t * (0.2548296 + t * (-0.2844967 + t * (1.4214137 + t * (-1.453152 + t * 1.0614054)))) * (-z * z).exp();
    if x >= 0.0 { 1.0 - tail / 2.0 } else { tail / 2.0 }
}

impl Cast {
    fn scale(&self) -> f32 { self.dpi as f32 / 96.0 }

    /// Pixels the picture is larger than the pane on every side.
    pub fn margin(&self) -> i32 { (MARGIN * self.scale()).ceil() as i32 }

    pub fn size(&self) -> (i32, i32) { (self.width + 2 * self.margin(), self.height + 2 * self.margin()) }

    /// Adds the shadow to `out`, premultiplied BGRA of [`Self::size`] that is all zero.
    pub fn paint(&self, out: &mut [u8]) {
        let (w, h) = self.size();
        if self.strength == 0 || self.width <= 0 || self.height <= 0 || out.len() < (w * h * 4) as usize { return }
        let (s, m) = (self.scale(), self.margin() as f32);
        let strength = self.strength as f32 / 255.0;
        // The blur of a plain box is the product of its two axes.
        let axis = |len: i32, extent: i32, sigma: f32, drop: f32| -> Vec<f32> {
            (0..len).map(|i| {
                let at = i as f32 + 0.5 - m - drop;
                cumulative(at / sigma) - cumulative((at - extent as f32) / sigma)
            }).collect()
        };
        let (sigma, drop) = (WIDE.0 * s, WIDE.1 * s);
        let (across, down) = (axis(w, self.width, sigma, 0.0), axis(h, self.height, sigma, drop));
        let (hw, hh) = (self.width as f32 / 2.0, self.height as f32 / 2.0);
        let r = self.radius.min(hw).min(hh);
        // Distance from the rounded edge, positive outside.
        let outside = |x: f32, y: f32| {
            let (qx, qy) = ((x - m - hw).abs() - hw + r, (y - m - hh).abs() - hh + r);
            let (ox, oy) = (qx.max(0.0), qy.max(0.0));
            (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
        };
        // Past this distance only the wide shadow is left, a plain product.
        let far = 4.5 * EDGE.0 * s + EDGE.1 * s + 1.0;
        let solid = (r + 2.0).ceil() as i32;
        let inner = (self.margin() + solid)..(self.margin() + self.width - solid);
        for y in 0..h {
            let line = &mut out[(y * w * 4) as usize..((y + 1) * w * 4) as usize];
            let far_row = (y as f32 + 0.5 - m - hh).abs() - hh > far;
            let row = y >= self.margin() + 2 && y < self.margin() + self.height - 2;
            let mut x = 0;
            while x < w {
                // Nothing to draw under the pane itself.
                if row && x == inner.start && !inner.is_empty() { x = inner.end; }
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let plain = far_row || (fx - m - hw).abs() - hw > far;
                let clear = if plain { 1.0 } else { (outside(fx, fy) + 0.5).clamp(0.0, 1.0) };
                if clear > 0.0 {
                    let wide = across[x as usize] * down[y as usize] * WIDE.2;
                    let near = if plain { 4.0 } else { outside(fx, fy - EDGE.1 * s) / (EDGE.0 * s) };
                    let edge = if near < 4.0 { cumulative(-near) * EDGE.2 } else { 0.0 };
                    let alpha = (1.0 - (1.0 - wide) * (1.0 - edge)) * strength * clear * 255.0;
                    // A little noise hides the steps of such a slow gradient.
                    let noise = ((x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77)).wrapping_mul(0xC2B2_AE3D) >> 24;
                    line[(x * 4 + 3) as usize] = (alpha + noise as f32 / 256.0).min(255.0) as u8;
                }
                x += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(cast: &Cast) -> (Vec<u8>, i32, i32) {
        let (w, h) = cast.size();
        let mut px = vec![0u8; (w * h * 4) as usize];
        cast.paint(&mut px);
        (px, w, h)
    }

    #[test]
    fn it_is_darkest_at_the_bottom_edge_and_gone_at_the_border() {
        for dpi in [96, 144, 192] {
            let cast = Cast { width: 300, height: 200, radius: 12.0, dpi, strength: 255 };
            let (px, w, h) = picture(&cast);
            let a = |x: i32, y: i32| px[((y * w + x) * 4 + 3) as usize] as i32;
            let (m, mid) = (cast.margin(), w / 2);
            assert!(a(mid, m + 200) > a(mid, m - 1) + 15, "below more than above");
            let column: Vec<i32> = (m + 200..h).map(|y| a(mid, y)).collect();
            assert!(column.windows(2).all(|p| p[1] <= p[0] + 1), "it only fades outwards: {column:?}");
            for i in 0..w { assert!(a(i, 0) <= 2 && a(i, h - 1) <= 4, "no visible cut at the border"); }
            assert_eq!(a(mid, m + 100), 0, "nothing under the pane");
            assert_eq!(a(m + 6, m + 100), 0);
            assert!(a(m, m) > 0, "it fills the rounded corner");
        }
    }

    #[test]
    fn strength_scales_it_and_follows_how_solid_the_pane_is() {
        let full = Cast { width: 120, height: 40, radius: 12.0, dpi: 96, strength: 255 };
        let sum = |c: &Cast| picture(c).0.iter().map(|v| *v as u64).sum::<u64>();
        assert!(sum(&Cast { strength: 100, ..full }) < sum(&full) / 2);
        assert_eq!(sum(&Cast { strength: 0, ..full }), 0);
        assert_eq!(sum(&Cast { width: 0, ..full }), 0);
        assert_eq!(strength(Finish::Fade, 255, true), 0, "it would show where the pane is already gone");
        assert_eq!(strength(Finish::Glass, 40, true), 255);
        assert!(strength(Finish::Hairline, 40, false) < 80);
        assert_eq!(strength(Finish::Flat, 255, false), 255);
    }

    #[test]
    fn a_pane_smaller_than_its_corners_is_fine() {
        for (width, height) in [(1, 1), (4, 200), (200, 4)] {
            assert!(picture(&Cast { width, height, radius: 30.0, dpi: 240, strength: 255 }).0.iter().any(|v| *v > 0));
        }
    }
}
