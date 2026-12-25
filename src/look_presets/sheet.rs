//! Offscreen contact sheet: every Look preset on several wallpapers, through the real painters.
//! `CORRAL_QA_WALLS=<file.bgra>|<w>x<h>[;...]` adds local pictures; they are never part of the repo.
use super::LookPreset;
use crate::camouflage;
use crate::finish::Light;
use crate::geometry::Rect;
use crate::group_paint::{self, ButtonState, CtxSink, PaintInputs, TextMode};
use crate::render::{Align, RectF, Rgba, Surface, TextStyle};
use crate::settings::Settings;
use crate::tint::{self, Wallpaper};

const DPI: u32 = 144;
const W: usize = 1560;
const H: usize = 720;

fn wall(f: impl Fn(f32, f32) -> [f32; 3]) -> Wallpaper {
    let mut bgra = Vec::with_capacity(W * H * 4);
    for y in 0..H {
        for x in 0..W {
            let c = f(x as f32 / W as f32, y as f32 / H as f32).map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            bgra.extend([c[2], c[1], c[0], 255]);
        }
    }
    Wallpaper { origin: (0, 0), width: W as i32, height: H as i32, bgra, solid: None }
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

/// A colourful dusk with hard shapes, a pale paper-like picture and a nearly black one.
fn walls() -> Vec<(String, Wallpaper)> {
    let dusk = |x: f32, y: f32| {
        let ridge = |base: f32, a: f32, f: f32| base + a * (x * f).sin() + a * 0.5 * (x * f * 2.3 + 1.0).sin();
        let sky = mix([0.12, 0.10, 0.36], [0.98, 0.52, 0.36], y * 1.5);
        let sun = (((x - 0.68) * 2.6).powi(2) + (y - 0.42).powi(2)).sqrt();
        let mut c = if sun < 0.16 { [1.0, 0.86, 0.55] } else { mix([1.0, 0.7, 0.45], sky, (sun - 0.16) * 3.0) };
        if y > ridge(0.62, 0.07, 9.0) { c = [0.42, 0.20, 0.45]; }
        if y > ridge(0.76, 0.06, 13.0) { c = [0.10, 0.32, 0.42]; }
        if y > ridge(0.90, 0.04, 21.0) { c = [0.05, 0.12, 0.20]; }
        c
    };
    let pale = |x: f32, y: f32| {
        let d = ((x * 9.0 + y * 3.0).sin() * 0.5 + 0.5) * 0.10;
        if (x * 6.0 + y).fract() < 0.08 { [0.55, 0.72, 0.80] } else { [0.93 - d, 0.92 - d * 0.8, 0.88 - d * 0.4] }
    };
    let night = |x: f32, y: f32| mix([0.03, 0.04, 0.06], [0.10, 0.13, 0.19], (x * 3.1).sin().abs() * y);
    let mut out = vec![("dusk".to_string(), wall(dusk)), ("pale".into(), wall(pale)), ("night".into(), wall(night))];
    for (n, spec) in std::env::var("CORRAL_QA_WALLS").unwrap_or_default().split(';').filter(|s| !s.is_empty()).enumerate() {
        let (path, size) = spec.rsplit_once('|').expect("path|WxH");
        let (w, h) = size.split_once('x').expect("WxH");
        let bgra = std::fs::read(path).expect("wallpaper file");
        out.push((format!("local{n}"), Wallpaper { origin: (0, 0), width: w.parse().unwrap(), height: h.parse().unwrap(), bgra, solid: None }));
    }
    out
}

fn blit(under: &mut [u8], uw: usize, top: &[u8], tw: usize, th: usize, at: (usize, usize)) {
    for y in 0..th {
        for x in 0..tw {
            let (f, t) = ((y * tw + x) * 4, ((at.1 + y) * uw + at.0 + x) * 4);
            let inv = 255 - top[f + 3] as u32;
            for c in 0..3 { under[t + c] = (top[f + c] as u32 + (under[t + c] as u32 * inv + 127) / 255).min(255) as u8; }
        }
    }
}

/// One Corral as the desktop draws it.
fn corral(canvas: &mut Wallpaper, sampled: &Wallpaper, s: &Settings, rect: Rect, title: &str) {
    let (w, h) = (rect.width() as usize, rect.height() as usize);
    let screen = [rect.left, rect.top, rect.right, rect.bottom];
    let samples = camouflage::sample_rect(sampled, screen, 32);
    let mean = camouflage::mean_color(&samples);
    let strength = camouflage_percent(s);
    let body_rgb = if s.desktop_blend_icons && s.desktop_blend_corral_backgrounds {
        let c = camouflage::harmonize_body_color(s.blend_style(), camouflage::runtime::colorref_argb(s.color), mean, strength, true);
        [(c >> 16) as u8, (c >> 8) as u8, c as u8]
    } else { group_paint::colorref_rgb(s.color) };
    let fill_alpha = group_paint::see_through_alpha(s.transparency_factor as i64);
    let m = group_paint::metrics(DPI);
    let strip = Rect::new(0, 0, w as i32, m.title_h);
    let text_w = group_paint::measure_title(title, DPI, 600, false);
    let layout = group_paint::layout_title(&group_paint::TitleLayoutInput { strip, dpi: DPI, want: Default::default(), folder: false, text_w });
    let paint = PaintInputs {
        outer: Rect::new(0, 0, w as i32, h as i32), strip: Some(strip), strip_above: true, folded: false, dpi: DPI, square_edges: s.square_edges,
        body_rgb, fill_alpha, shade: s.darken_titlebars, outline: s.outline, fade: 1.0,
        reveal: group_paint::reveal_for(s.label_mode, false, 0.0), strip_hover: 0.0, text: TextMode::Auto, backdrop_mean: s.finish().behind(mean, s.background_blur_enabled),
        title, weight: 600, italic: false, layout, menu: ButtonState::Rest, up: ButtonState::Rest, close: ButtonState::Rest, buttons: 0.0,
        tabs: None, high_contrast: None,
    };
    let mut surface = Surface::new(w as u32, h as u32).unwrap();
    surface.draw(|ctx| { ctx.clear(Rgba::TRANSPARENT); group_paint::paint_fills(&mut CtxSink(ctx), &paint) }).unwrap();
    let mut mask = Surface::new(w as u32, h as u32).unwrap();
    mask.draw(|ctx| { ctx.clear(Rgba::TRANSPARENT); group_paint::paint_mask(&mut CtxSink(ctx), &paint) }).unwrap();
    let shape = group_paint::finish_shape(&paint);
    if s.background_blur_enabled {
        tint::composite_backdrop_from(surface.pixels_mut(), mask.pixels(), w, h, (rect.left, rect.top), 255, s.finish().lens(shape, DPI, paint.text_rgb()).as_ref(), sampled);
    }
    s.finish().paint_light(surface.pixels_mut(), mask.pixels(), w, h, &Light { shape, dpi: DPI, fade: 255, accents: crate::finish::accents(&camouflage::coarse_grid_4x4(&samples)), ink: paint.text_rgb() });
    let mut icons = Surface::new(w as u32, h as u32).unwrap();
    let colors = [0xE85D50u32, 0xF2C14E, 0x3E8EF7, 0xEDEFF2, 0x5BB5A2, 0x7A5CF0];
    let (cell, size) = (w as f32 / 3.0, 60.0);
    let slot = |i: usize| (cell * ((i % 3) as f32 + 0.5), m.title_h as f32 + 20.0 + 112.0 * (i / 3) as f32);
    icons.draw(|ctx| {
        ctx.clear(Rgba::TRANSPARENT);
        for (i, c) in colors.iter().enumerate() {
            let (cx, y) = slot(i);
            let c = Rgba::new((c >> 16) as u8, (c >> 8) as u8, *c as u8, 255);
            ctx.fill_rounded_rect(RectF::new(cx - size / 2.0, y, cx + size / 2.0, y + size), 14.0, c)?;
            ctx.fill_rounded_rect(RectF::new(cx - 14.0, y + 16.0, cx + 14.0, y + 44.0), 6.0, Rgba::new(255, 255, 255, 210))?;
        }
        Ok(())
    }).unwrap();
    if s.desktop_blend_icons {
        let backdrop = sampled.sample_grid(screen, w, h);
        camouflage::apply_style_bytes(s.blend_style(), icons.pixels_mut(), &backdrop, strength, true);
    }
    let ink = group_paint::auto_text(camouflage::composite_backdrop(body_rgb, paint.backdrop_mean, 255 - fill_alpha));
    let icon_pixels = icons.pixels().to_vec();
    surface.draw(|ctx| {
        ctx.draw_bitmap(&icon_pixels, w as u32, h as u32, RectF::new(0.0, 0.0, w as f32, h as f32), 1.0)?;
        for (i, label) in ["report.pdf", "Photos", "Browser", "notes.txt", "Music", "Studio"].iter().enumerate() {
            let (cx, y) = slot(i);
            ctx.draw_text(label, RectF::new(cx - cell / 2.0, y + size + 6.0, cx + cell / 2.0, y + size + 32.0), &TextStyle {
                family: crate::style::FONT, size_px: 18.0, weight: 400, color: Rgba::new(ink[0], ink[1], ink[2], 255), align: Align::Center,
                shadow: Some(if group_paint::prefers_dark_backdrop(ink) { crate::style::LABEL_SHADOW } else { Rgba::new(255, 255, 255, 130) }) })?;
        }
        group_paint::paint_chrome(&mut CtxSink(ctx), &paint)
    }).unwrap();
    let cw = canvas.width as usize;
    let cast = crate::soft_shadow::Cast { width: w as i32, height: h as i32, radius: paint.radius(), dpi: DPI,
        strength: crate::soft_shadow::strength(s.finish(), fill_alpha, s.background_blur_enabled) };
    let ((sw, sh), m) = (cast.size(), cast.margin());
    let mut shadow = vec![0u8; (sw * sh * 4) as usize];
    cast.paint(&mut shadow);
    for y in 0..sh {
        for x in 0..sw {
            let (cx, cy) = (rect.left - m + x, rect.top - m + y);
            if cx < 0 || cy < 0 || cx >= canvas.width || cy >= canvas.height { continue; }
            let (keep, t) = (255 - shadow[((y * sw + x) * 4 + 3) as usize] as u32, (cy as usize * cw + cx as usize) * 4);
            for c in 0..3 { canvas.bgra[t + c] = (canvas.bgra[t + c] as u32 * keep / 255) as u8; }
        }
    }
    blit(&mut canvas.bgra, cw, surface.pixels(), w, h, (rect.left as usize, rect.top as usize));
}

fn camouflage_percent(s: &Settings) -> u8 {
    ((u32::from(s.desktop_blend_icon_opacity as u8) * 100 + 127) / 255) as u8
}

#[test]
fn preset_contact_sheet() {
    let root = std::path::PathBuf::from(std::env::var("CORRAL_QA_SHEET_DIR").unwrap_or_else(|_| "target/look-presets-qa".into()));
    std::fs::create_dir_all(&root).unwrap();
    for (name, wall) in walls() {
        let mut canvas = Wallpaper { origin: (0, 0), width: wall.width, height: wall.height, bgra: wall.bgra.clone(), solid: None };
        let (cols, gap) = (3, 48);
        let (cw, ch) = ((wall.width - gap * (cols + 1)) / cols, 300);
        let rows = (LookPreset::ALL.len() as i32 + cols - 1) / cols;
        let pitch = (wall.height - rows * ch) / (rows + 1);
        for (i, preset) in LookPreset::ALL.into_iter().enumerate() {
            let mut s = Settings::default();
            preset.apply(&mut s);
            let blurred = s.background_blur_enabled.then(|| tint::sample_blur(&wall, s.background_blur_radius)).flatten();
            let (col, row) = (i as i32 % cols, i as i32 / cols);
            let (x, y) = (gap + col * (cw + gap), pitch.max(0) + row * (ch + pitch.max(0)));
            if y + ch > wall.height { continue; }
            corral(&mut canvas, blurred.as_ref().unwrap_or(&wall), &s, Rect::new(x, y, x + cw, y + ch), &format!("{}{}6", preset.label(), group_paint::COUNT_MARK));
        }
        let mut out = Surface::new(canvas.width as u32, canvas.height as u32).unwrap();
        out.pixels_mut().copy_from_slice(&canvas.bgra);
        out.save_png(&root.join(format!("{name}.png"))).unwrap();
    }
}
