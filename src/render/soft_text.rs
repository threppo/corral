//! Text with a soft shadow, for labels on a picture. The shadow is a real blur of the letters (a wide faint one
//! and a tight one under them), so it lifts the text without a hard dark copy next to it. Every label is made
//! once and then drawn as a picture, which is also quicker than laying out the text again on each frame.
use super::{Align, Ctx, Rgba, RectF, Surface, TextStyle};
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::Result;

/// How the text fills its box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Flow {
    /// One line, vertically centred.
    Line,
    /// Up to so many lines from the top.
    Label(u32),
}

#[derive(PartialEq, Eq, Hash)]
struct Key {
    text: Box<str>,
    family: Box<str>,
    size: u32,
    weight: u16,
    align: u8,
    ink: [u8; 3],
    shadow: [u8; 4],
    width: i32,
    height: i32,
    flow: Flow,
}

struct Sprite {
    pixels: Vec<u8>,
    width: u32,
    height: u32,
    /// Height of the text box used, as `draw_label` returns it.
    used: f32,
    /// Width and bottom of the letters themselves, in the text box.
    extent: (f32, f32),
}

#[derive(Default)]
struct Cache {
    sprites: HashMap<Key, Sprite>,
    bytes: usize,
}

/// A few hundred labels; past it the cache starts again.
const MAX_BYTES: usize = 12 << 20;

thread_local! { static CACHE: RefCell<Cache> = RefCell::default(); }

/// Room around the text for the wide shadow.
fn margin(size_px: f32) -> i32 {
    (size_px * 0.7).ceil() as i32
}

/// One channel blurred with a Gaussian of `sigma` pixels.
fn blur(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let reach = (sigma * 2.6).ceil().max(1.0) as isize;
    let mut kernel: Vec<f32> = (-reach..=reach).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
    let sum: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= sum);
    let pass = |src: &[f32], step: isize, len: usize, at: &dyn Fn(usize) -> usize| -> Vec<f32> {
        (0..w * h).map(|i| {
            let pos = at(i) as isize;
            kernel.iter().enumerate().map(|(k, weight)| {
                let d = k as isize - reach;
                if pos + d < 0 || pos + d >= len as isize { 0.0 } else { src[(i as isize + d * step) as usize] * weight }
            }).sum()
        }).collect()
    };
    let across = pass(src, 1, w, &|i| i % w);
    pass(&across, w as isize, h, &|i| i / w)
}

/// Puts the shadow under the white-on-nothing text in `pixels` and colours the letters.
fn shade(pixels: &mut [u8], w: usize, h: usize, ink: [u8; 3], shadow: [u8; 4], size_px: f32) {
    let letters: Vec<f32> = pixels.chunks_exact(4).map(|p| p[3] as f32 / 255.0).collect();
    let strength = shadow[3] as f32 / 255.0;
    let wide = blur(&letters, w, h, (size_px * 0.22).max(1.5));
    let tight = blur(&letters, w, h, (size_px * 0.075).max(0.7));
    let drop = (size_px / 12.0).round().max(1.0) as usize;
    for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
        let below = |v: &[f32], gain: f32| if i >= drop * w { (v[i - drop * w] * gain).min(1.0) } else { 0.0 };
        let dark = 1.0 - (1.0 - below(&tight, 1.3) * 0.85 * strength) * (1.0 - below(&wide, 2.4) * 0.80 * strength);
        let (a, under) = (letters[i], dark * (1.0 - letters[i]));
        for (slot, c) in [(0, 2usize), (1, 1), (2, 0)] {
            p[slot] = (ink[c] as f32 * a + shadow[c] as f32 * under + 0.5) as u8;
        }
        p[3] = ((a + under) * 255.0 + 0.5) as u8;
    }
}

pub(super) fn draw(ctx: &Ctx, text: &str, rect: RectF, style: &TextStyle, shadow: Rgba, flow: Flow) -> Result<f32> {
    if style.color.a == 0 { return Ok(0.0) }
    let pad = margin(style.size_px) as f32;
    with_sprite(text, rect, style, shadow, flow, |sprite| {
        let at = (rect.left.round() - pad, rect.top.round() - pad);
        let dest = RectF::new(at.0, at.1, at.0 + sprite.width as f32, at.1 + sprite.height as f32);
        ctx.draw_bitmap(&sprite.pixels, sprite.width, sprite.height, dest, style.color.a as f32 / 255.0)?;
        Ok(sprite.used)
    }).map(|used| used.unwrap_or(0.0))
}

/// Width and bottom of the letters of a label in `rect`, measured on the picture that will be drawn.
pub(super) fn extent(text: &str, rect: RectF, style: &TextStyle, shadow: Rgba, lines: u32) -> Result<(f32, f32)> {
    with_sprite(text, rect, style, shadow, Flow::Label(lines), |sprite| Ok(sprite.extent)).map(|e| e.unwrap_or_default())
}

fn with_sprite<T>(text: &str, rect: RectF, style: &TextStyle, shadow: Rgba, flow: Flow, then: impl FnOnce(&Sprite) -> Result<T>) -> Result<Option<T>> {
    // A label that fades keeps one picture; the shadow fades with its text.
    let strength = ((shadow.a as u32 * 255 / (style.color.a as u32).max(1) + 2) & !3).min(255) as u8;
    let (width, height) = ((rect.right - rect.left).round() as i32, (rect.bottom - rect.top).round() as i32);
    if width <= 0 || height <= 0 || width > 4096 || height > 4096 { return Ok(None) }
    let key = Key {
        text: text.into(), family: style.family.into(), size: style.size_px.to_bits(), weight: style.weight,
        align: match style.align { Align::Left => 0, Align::Center => 1, Align::Right => 2 },
        ink: [style.color.r, style.color.g, style.color.b], shadow: [shadow.r, shadow.g, shadow.b, strength],
        width, height, flow,
    };
    let pad = margin(style.size_px);
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if !cache.sprites.contains_key(&key) {
            let sprite = make(text, width, height, pad, style, &key)?;
            if cache.bytes + sprite.pixels.len() > MAX_BYTES { *cache = Cache::default(); }
            cache.bytes += sprite.pixels.len();
            let _ = cache.sprites.insert(Key { text: key.text.clone(), family: key.family.clone(), ..key }, sprite);
        }
        then(&cache.sprites[&key]).map(Some)
    })
}

fn make(text: &str, width: i32, height: i32, pad: i32, style: &TextStyle, key: &Key) -> Result<Sprite> {
    // Only as tall as the text can be: a selected label may be given a whole column.
    let line = (style.size_px * 1.33).ceil();
    let box_h = match key.flow { Flow::Line => height, Flow::Label(lines) => height.min((line * lines.max(1) as f32).ceil() as i32) };
    let (w, h) = ((width + 2 * pad) as u32, (box_h + 2 * pad) as u32);
    let mut surface = Surface::new(w, h)?;
    let plain = TextStyle { shadow: None, color: Rgba::new(255, 255, 255, 255), ..*style };
    let place = RectF::new(pad as f32, pad as f32, (pad + width) as f32, (pad + box_h) as f32);
    let mut used = box_h as f32;
    surface.draw(|ctx| {
        ctx.clear(Rgba::TRANSPARENT);
        match key.flow {
            Flow::Line => ctx.draw_text(text, place, &plain),
            Flow::Label(lines) => ctx.draw_label(text, place, &plain, lines).map(|h| used = h),
        }
    })?;
    let mut pixels = surface.pixels().to_vec();
    let (mut left, mut right, mut bottom) = (w as usize, 0, 0);
    for (i, _) in pixels.chunks_exact(4).enumerate().filter(|(_, p)| p[3] > 24) {
        let (x, y) = (i % w as usize, i / w as usize);
        (left, right, bottom) = (left.min(x), right.max(x + 1), y + 1);
    }
    let extent = (right.saturating_sub(left) as f32, (bottom as f32 - pad as f32).max(0.0));
    shade(&mut pixels, w as usize, h as usize, key.ink, key.shadow, style.size_px);
    Ok(Sprite { pixels, width: w, height: h, used, extent })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(alpha: u8) -> TextStyle<'static> {
        TextStyle { family: "Segoe UI", size_px: 12.0, weight: 400, color: Rgba::new(255, 255, 255, alpha), align: Align::Center,
            shadow: Some(Rgba::new(0, 0, 0, (200 * alpha as u32 / 255) as u8)) }
    }

    fn painted(alpha: u8) -> Vec<u8> {
        let mut s = Surface::new(120, 60).unwrap();
        s.draw(|ctx| { ctx.clear(Rgba::new(180, 180, 180, 255)); ctx.draw_label("Notes", RectF::new(20.0, 16.0, 100.0, 48.0), &style(alpha), 2).map(|_| ()) }).unwrap();
        s.pixels().to_vec()
    }

    #[test]
    fn a_label_has_bright_letters_in_a_soft_dark_halo() {
        let px = painted(255);
        let levels: Vec<u8> = px.chunks_exact(4).map(|p| p[1]).collect();
        assert!(levels.iter().any(|v| *v > 235), "letters");
        assert!(levels.iter().any(|v| *v < 110), "darker around them");
        // No hard edge: neighbours outside the letters differ by a step, not by the whole shadow.
        assert_eq!(levels[0], 180, "the corner is untouched");
        let row = &levels[45 * 120..46 * 120];
        assert!(row.windows(2).all(|p| p[0].abs_diff(p[1]) < 40), "below the text the shadow runs out smoothly");
    }

    #[test]
    fn a_fading_label_reuses_its_picture() {
        CACHE.with(|c| *c.borrow_mut() = Cache::default());
        for alpha in [255u8, 200, 120, 30] { painted(alpha); }
        assert!(CACHE.with(|c| c.borrow().sprites.len()) <= 2, "rounding of the shadow may give a second one");
    }

    #[test]
    fn the_blur_keeps_the_amount_of_ink() {
        let mut src = vec![0.0f32; 41 * 41];
        src[20 * 41 + 20] = 1.0;
        let out = blur(&src, 41, 41, 2.0);
        assert!((out.iter().sum::<f32>() - 1.0).abs() < 0.02);
        assert!(out[20 * 41 + 20] < 0.1 && out[20 * 41 + 21] > out[20 * 41 + 24]);
    }
}
