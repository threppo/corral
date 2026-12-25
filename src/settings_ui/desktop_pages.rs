//! U2 page-specific compound rows. Geometry is shared by rendering, hit testing and focus.
//! These are Corral designs from settings-redesign-spec section 7.
use crate::lang::tr;
use super::*;

pub(super) fn owns(page: Page) -> bool {
    matches!(
        page,
        Page::Welcome | Page::Tabs | Page::Hide | Page::Peek | Page::Pages | Page::Layout
    )
}
pub(super) fn grid(kind: RowKind) -> bool {
    matches!(kind, RowKind::ExploreTile | RowKind::TabStyleTile | RowKind::PresetTile | RowKind::Scene | RowKind::PictureTile)
}
pub(super) fn custom(kind: RowKind) -> bool {
    grid(kind) || kind == RowKind::Status
}
/// The click on one choice of a setting, drawn as a segment or as a picture.
pub(super) fn choice_hit(row: &Row, value: i64) -> Hit {
    if row.bind == Some(Field::SwipeAnimate) {
        Hit::AnimationMode(value)
    } else if row.secondary_bind.is_some() {
        Hit::FoldMode(value)
    } else {
        row.bind.map_or(Hit::Nothing, |f| Hit::Radio(f, value))
    }
}
/// Whether two clicks choose between values of the same setting.
pub(super) fn same_choice(a: Hit, b: Hit) -> bool {
    match (a, b) {
        (Hit::Radio(f, _), Hit::Radio(g, _)) => f == g,
        (Hit::FoldMode(_), Hit::FoldMode(_)) | (Hit::AnimationMode(_), Hit::AnimationMode(_)) => true,
        _ => false,
    }
}
/// The Look preset a tile stands for.
pub(super) fn preset(row: &Row) -> Option<crate::look_presets::LookPreset> {
    crate::look_presets::LookPreset::ALL.get(usize::try_from(row.value).ok()?).copied()
}
pub(super) fn columns(kind: RowKind, count: usize, width: f32) -> usize {
    if matches!(kind, RowKind::Scene | RowKind::PictureTile) {
        return count.clamp(1, 3);
    }
    // Four 132-DIP tab tiles cannot fit the minimum content width without cutting their labels.
    // Keep Welcome in two columns; tab previews wrap to two columns below 564 DIPs.
    if kind == RowKind::TabStyleTile && width >= 564.0 {
        4
    } else if kind == RowKind::PresetTile && width >= 480.0 {
        3
    } else {
        2
    }
}
/// The moving picture of a tile: a choice has a frame around it, a gesture does not.
fn scene_picture(row: &Row, x: f32, y: f32, w: f32, dpi: u32) -> RectF {
    let inset = if row.kind == RowKind::PictureTile { scf(8.0, dpi).round() } else { 0.0 };
    let (left, top, width) = (x.round() + inset, y.round() + inset, (w - 2.0 * inset).round());
    RectF::new(left, top, left + width, top + row.picture.map_or(0.0, |p| p.height(width)))
}
/// The text under it: size and line height.
fn caption_size(kind: RowKind) -> (f32, f32) { if kind == RowKind::PictureTile { (14.0, 20.0) } else { (12.0, 16.0) } }
/// The picture on a preset tile, and the DPI at which the sample Corral fits it with a margin.
fn preset_picture(x: f32, y: f32, w: f32, dpi: u32) -> (RectF, u32) {
    let (inset, margin) = (scf(8.0, dpi), scf(10.0, dpi));
    let width = (w - 2.0 * inset).round();
    let scale = (width - 2.0 * margin) / super::sample_corral::WIDTH;
    let height = (super::sample_corral::HEIGHT * scale + 2.0 * margin).round();
    let (left, top) = ((x + inset).round(), (y + inset).round());
    (RectF::new(left, top, left + width, top + height), (scale * 96.0).floor().max(1.0) as u32)
}
pub(super) fn row_height(row: &Row, width: f32, dpi: u32) -> Result<f32> {
    if row.kind == RowKind::TabStyleTile {
        return Ok(scf(120.0, dpi));
    }
    if row.kind == RowKind::PresetTile {
        return Ok(preset_picture(0.0, 0.0, width, dpi).0.bottom + scf(36.0, dpi));
    }
    if matches!(row.kind, RowKind::Scene | RowKind::PictureTile) {
        let picture = scene_picture(row, 0.0, 0.0, width, dpi);
        let (size, line) = caption_size(row.kind);
        let lines = wrap(tr(row.text), scf(size, dpi), 600, picture.right - picture.left - scf(4.0, dpi))?.len() as f32;
        return Ok(picture.bottom + scf(if row.kind == RowKind::PictureTile { 16.0 } else { 8.0 } + lines * line, dpi));
    }
    let reserved = match row.kind {
        RowKind::ExploreTile => 102.0,
        RowKind::Status => 104.0,
        _ => 36.0,
    };
    let text_width = (width - scf(reserved, dpi)).max(scf(40.0, dpi));
    let title = wrap(tr(row.text), scf(14.0, dpi), 600, text_width)?.len() as f32 * scf(20.0, dpi);
    let desc = row
        .desc
        .map(|s| wrap(tr(s), scf(12.0, dpi), 400, text_width))
        .transpose()?
        .map_or(0.0, |v| v.len() as f32 * scf(16.0, dpi));
    Ok((title + desc + scf(26.0, dpi)).max(scf(
        if row.kind == RowKind::ExploreTile {
            64.0
        } else {
            58.0
        },
        dpi,
    )))
}
fn text(
    ctx: &crate::render::Ctx,
    s: &str,
    r: RectF,
    size: f32,
    weight: u16,
    color: Rgba,
    dpi: u32,
) -> Result<()> {
    ctx.draw_text_cached(
        s,
        r,
        &style(
            kit::theme::font_family(),
            scf(size, dpi),
            weight,
            color,
            Align::Left,
        ),
    )
}
fn glyph(
    ctx: &crate::render::Ctx,
    s: &str,
    r: RectF,
    size: f32,
    color: Rgba,
    dpi: u32,
) -> Result<()> {
    ctx.draw_text_cached(
        s,
        r,
        &style(icon_family(), scf(size, dpi), 400, color, Align::Center),
    )
}
pub(super) fn draw(
    ctx: &crate::render::Ctx,
    lay: &RowLay,
    theme: &Theme,
    dpi: u32,
    settings: &Settings,
) -> Result<()> {
    use kit::controls::Control;
    let t = kit::theme::Theme::new(theme.light);
    let (row, x, y, w, h) = (&lay.row, lay.x, lay.y, lay.w, lay.h);
    let px = |v| scf(v, dpi);
    if matches!(row.kind, RowKind::Scene | RowKind::PictureTile) {
        let bounds = RectF::new(x, y, x + w, y + h);
        let choice = row.kind == RowKind::PictureTile;
        let selected = choice && row.current_value(settings) == row.value;
        let under = if !choice { theme.panel_bg } else if lay.enabled && control_pointer_state(bounds).0 { t.control_hover } else { t.surface };
        if choice {
            ctx.framed_rounded_rect(bounds, px(8.0), px(if selected { 2.0 } else { 1.0 }), under, if selected { t.accent } else { t.border })?;
        }
        let picture = scene_picture(row, x, y, w, dpi);
        if let Some(scene) = row.picture {
            if lay.enabled { super::scenes::show(ctx, picture, scene, under)?; } else { scene.draw(ctx, picture, scene.rest())?; }
        }
        let (size, line) = caption_size(row.kind);
        let mut yy = picture.bottom + px(if choice { 7.0 } else { 6.0 });
        for text_line in wrap(tr(row.text), px(size), if selected { 600 } else { 400 }, picture.right - picture.left - px(4.0))? {
            text(ctx, &text_line, RectF::new(picture.left + px(2.0), yy, picture.right, yy + px(line)), size, if selected { 600 } else { 400 }, if choice { t.text } else { t.secondary }, dpi)?;
            yy += px(line);
        }
        if !lay.enabled { ctx.fill_rect(bounds, super::with_alpha(theme.panel_bg, 150))?; }
        return Ok(());
    }
    if grid(row.kind) {
        let bounds = RectF::new(x, y, x + w, y + h);
        let hovered = control_pointer_state(bounds).0;
        let selected = row.kind == RowKind::TabStyleTile && settings.get(Field::TabsStyle) == row.value
            || row.kind == RowKind::PresetTile && preset(row).is_some_and(|p| p.is_current(settings));
        ctx.framed_rounded_rect(
            bounds,
            px(8.0),
            px(if selected { 2.0 } else { 1.0 }),
            if hovered { t.control_hover } else { t.surface },
            if selected { t.accent } else { t.border },
        )?;
        if let Some(preset) = preset(row).filter(|_| row.kind == RowKind::PresetTile) {
            let (picture, small) = preset_picture(x, y, w, dpi);
            super::sample_corral::draw_preset(ctx, picture, small, settings, preset, theme)?;
            let label = RectF::new(picture.left + px(2.0), picture.bottom + px(7.0), picture.right, picture.bottom + px(27.0));
            return text(ctx, tr(row.text), label, 14.0, if selected { 600 } else { 400 }, t.text, dpi);
        }
    }
    if row.kind == RowKind::TabStyleTile {
        let preview = RectF::new(x + px(11.0), y + px(11.0), x + w - px(11.0), y + px(75.0));
        ctx.fill_rounded_rect(preview, px(4.0), t.surface_raised)?;
        let pw = preview.right - preview.left;
        let strip = RectF::new(
            preview.left + px(5.0),
            preview.top + px(5.0),
            preview.right - px(5.0),
            preview.top + px(17.0),
        );
        if row.value == 0 {
            ctx.fill_rect(strip, t.border)?;
            ctx.fill_rect(
                RectF::new(
                    strip.left + px(5.0),
                    strip.top + px(5.0),
                    strip.left + pw * 0.42,
                    strip.top + px(7.0),
                ),
                t.secondary,
            )?;
            glyph(
                ctx,
                "\u{E70D}",
                RectF::new(strip.right - px(13.0), strip.top, strip.right, strip.bottom),
                10.0,
                t.secondary,
                dpi,
            )?;
        } else {
            for i in 0..3 {
                let tw = (strip.right - strip.left - px(4.0)) / 3.0;
                let left = (strip.left + i as f32 * (tw + px(2.0))).round();
                let r = RectF::new(left, strip.top, left + tw, strip.bottom);
                // Only Rounded has rounded tabs.
                let radius = if row.value == 3 { 6.0 } else { 0.0 };
                let fill = if i == 0 { t.control } else { t.border };
                if row.value >= 2 {
                    ctx.framed_rounded_rect(r, px(radius), px(1.0), fill, t.border_strong)?;
                } else {
                    ctx.fill_rounded_rect(r, px(radius), fill)?;
                }
                ctx.fill_rect(
                    RectF::new(
                        left + px(5.0),
                        r.top + px(5.0),
                        left + tw - px(5.0),
                        r.top + px(7.0),
                    ),
                    t.secondary,
                )?;
                if row.value == 1 && i == 0 {
                    ctx.fill_rect(
                        RectF::new(left, r.bottom - px(2.0), left + tw, r.bottom),
                        t.accent,
                    )?;
                }
            }
        }
        for i in 0..4 {
            let left = preview.left + px(9.0) + i as f32 * (pw - px(25.0)) / 4.0;
            ctx.fill_rounded_rect(
                RectF::new(
                    left,
                    preview.top + px(31.0),
                    left + px(12.0),
                    preview.top + px(43.0),
                ),
                px(2.0),
                t.border_strong,
            )?;
        }
        let radio = RectF::new(x + px(11.0), y + px(86.0), x + px(31.0), y + px(106.0));
        kit_draw(
            ctx,
            Control::Radio,
            radio,
            "",
            true,
            settings.get(Field::TabsStyle) == row.value,
            theme,
            dpi,
            0.0,
        )?;
        return text(
            ctx,
            tr(row.text),
            RectF::new(x + px(39.0), y + px(86.0), x + w - px(10.0), y + px(106.0)),
            14.0,
            400,
            t.text,
            dpi,
        );
    }
    let (tx, right, mut yy) = if row.kind == RowKind::ExploreTile {
        let badge = RectF::new(x + px(14.0), y + px(12.0), x + px(50.0), y + px(48.0));
        ctx.fill_rounded_rect(badge, px(6.0), t.accent_subtle)?;
        let g = row
            .goto
            .map(|p| p.glyph())
            .unwrap_or('\u{E80F}')
            .to_string();
        glyph(ctx, &g, badge, 20.0, t.text, dpi)?;
        glyph(
            ctx,
            "\u{E76C}",
            RectF::new(x + w - px(26.0), y, x + w - px(10.0), y + h),
            12.0,
            t.secondary,
            dpi,
        )?;
        (x + px(62.0), x + w - px(40.0), y + px(12.0))
    } else if row.kind == RowKind::Status {
        kit::hero::draw(ctx, RectF::new(x, y + px(16.0), x + px(32.0), y + px(48.0)))?;
        kit_draw(
            ctx,
            Control::Toggle,
            RectF::new(
                x + w - px(40.0),
                y + (h - px(20.0)) / 2.0,
                x + w,
                y + (h + px(20.0)) / 2.0,
            ),
            "",
            true,
            settings.is_on(Field::EnableCorral),
            theme,
            dpi,
            0.0,
        )?;
        (x + px(48.0), x + w - px(56.0), y + px(12.0))
    } else {
        (x, x + w, y + px(12.0))
    };
    let off = row.kind == RowKind::Status && !settings.is_on(Field::EnableCorral);
    let title = if off { crate::lang::tr("Corral is off") } else { tr(row.text) };
    for line in wrap(title, px(14.0), 600, right - tx)? {
        text(
            ctx,
            &line,
            RectF::new(tx, yy, right, yy + px(20.0)),
            14.0,
            600,
            t.text,
            dpi,
        )?;
        yy += px(20.0);
    }
    yy += px(2.0);
    if let Some(desc) = if off { Some(content::CORRAL_OFF_DESC) } else { row.desc } {
        for line in wrap(tr(desc), px(12.0), 400, right - tx)? {
            text(
                ctx,
                &line,
                RectF::new(tx, yy, right, yy + px(16.0)),
                12.0,
                400,
                t.secondary,
                dpi,
            )?;
            yy += px(16.0);
        }
    }
    Ok(())
}

/// Arrow movement within a group of choices.
pub(super) fn radio_step(key: usize, position: usize, len: usize) -> usize {
    if matches!(key, 0x26 | 0x25) {
        position.saturating_sub(1)
    } else {
        (position + 1).min(len.saturating_sub(1))
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    const PAGES: [Page; 6] = [
        Page::Welcome,
        Page::Tabs,
        Page::Hide,
        Page::Peek,
        Page::Pages,
        Page::Layout,
    ];
    fn settings() -> Settings {
        let mut s = Settings::default();
        s.set(Field::SwipeEnabled, 1);
        s.set(Field::TabsMouseover, 1);
        s.set(Field::HotCornerEnabled, 1);
        s.set(Field::SnapSpaced, 1);
        s
    }
    #[test]
    fn u2_tiles_pointer_and_keyboard_targets_at_all_dpis() -> Result<()> {
        let s = settings();
        for dpi in [96, 120, 144, 240] {
            for width in [760.0, 1000.0] {
                let (w, h) = (sc(width, dpi), sc(520.0, dpi));
                for page in [Page::Welcome, Page::Tabs] {
                    let lay = layout_page(page, &s, dpi, w as f32, h as f32, 0)?;
                    let rows: Vec<_> = lay
                        .sections
                        .iter()
                        .flat_map(|s| &s.rows)
                        .filter(|r| grid(r.row.kind) && r.row.kind != RowKind::Scene)
                        .collect();
                    assert_eq!(rows.len(), if page == Page::Welcome { 10 } else { 4 });
                    let targets = focus_targets_with(&s, &[], page, dpi, w, h, 0)?;
                    if page == Page::Tabs {
                        let mut position = 0;
                        for (key, expect) in [
                            (0x27, 1),
                            (0x27, 2),
                            (0x27, 3),
                            (0x27, 3),
                            (0x25, 2),
                            (0x25, 1),
                            (0x25, 0),
                            (0x25, 0),
                        ] {
                            position = radio_step(key, position, 4);
                            assert_eq!(position, expect);
                            assert!(
                                targets.iter().any(|(hit, _)| *hit
                                    == Hit::Radio(Field::TabsStyle, position as i64))
                            );
                        }
                    }
                    for row in rows {
                        let expected = if page == Page::Welcome {
                            Hit::Goto(row.row.goto.unwrap())
                        } else {
                            Hit::Radio(Field::TabsStyle, row.row.value)
                        };
                        let center = (
                            ((row.x + row.w / 2.0).round()) as i32,
                            ((row.y + row.h / 2.0).round()) as i32,
                        );
                        assert_eq!(hit_test(&s, page, center, dpi, w, h, 0)?, expected);
                        assert!(
                            targets.iter().any(|(hit, _)| *hit == expected),
                            "missing Enter/Space focus target {expected:?}"
                        );
                        // The gaps between tiles are inert.
                        assert_eq!(
                            hit_test(
                                &s,
                                page,
                                ((row.x + row.w + scf(3.0, dpi)) as i32, center.1),
                                dpi,
                                w,
                                h,
                                0
                            )?,
                            Hit::Nothing
                        );
                        let scroll = (row.y - scf(40.0, dpi)).max(0.0) as i32;
                        assert_eq!(
                            hit_test(&s, page, (center.0, center.1 - scroll), dpi, w, h, scroll)?,
                            expected
                        );
                    }
                }
            }
        }
        Ok(())
    }
    #[test]
    fn u2_segmented_mapping_both_directions_and_keyboard() -> Result<()> {
        let mut s = settings();
        let row = content(Page::Pages).sections[3].rows[0];
        for value in [0, 1, 2, 1, 0, 2] {
            assert!(content::apply_animation(&mut s, value));
            assert_eq!(row.current_value(&s), value);
            assert_eq!(s.swipe_animation_style, value as u32);
            assert_eq!(s.is_on(Field::SwipeAnimate), value > 0);
            assert_eq!(s.is_on(Field::SwipeBounce), value == 2);
        }
        let before = s.clone();
        assert!(!content::apply_animation(&mut s, 3));
        assert_eq!(before, s);
        for dpi in [96, 120, 144, 240] {
            for page in [Page::Pages, Page::Hide] {
                let lay = layout_page(page, &s, dpi, scf(760.0, dpi), scf(520.0, dpi), 0)?;
                let tiles: Vec<_> = lay.sections.iter().flat_map(|s| &s.rows).filter(|r| r.row.kind == RowKind::PictureTile).collect();
                assert_eq!(tiles.len(), 3);
                for (i, tile) in tiles.iter().enumerate() {
                    let i = i as i64;
                    let hit = hit_test(
                        &s,
                        page,
                        ((tile.x + tile.w / 2.0) as i32, (tile.y + tile.h / 2.0) as i32),
                        dpi,
                        sc(760.0, dpi),
                        sc(520.0, dpi),
                        0,
                    )?;
                    assert_eq!(
                        hit,
                        if page == Page::Pages {
                            Hit::AnimationMode(i)
                        } else {
                            Hit::Radio(Field::QuickHideWhat, i)
                        }
                    );
                }
            }
        }
        Ok(())
    }
    #[test]
    fn u2_idle_dropdown_round_trip_never_and_existing_autoshow_side_effects() {
        let mut s = Settings::default();
        let row = content(Page::Hide).sections[2].rows[0];
        for delay in [1, 1000, 30000, 120000, 600000] {
            assert!(content::apply_idle_mode(&mut s, delay));
            assert_eq!(row.current_value(&s), delay);
            assert!(s.is_on(Field::AutoShow));
            assert!(content::apply_idle_mode(&mut s, 0));
            assert_eq!(row.current_value(&s), 0);
            assert!(!s.is_on(Field::AutoHideIdle));
            assert_eq!(
                s.quick_hide_auto_hide_on_idle, 0,
                "existing schema encodes Never as zero"
            );
            assert!(content::apply_idle_mode(&mut s, delay));
            assert_eq!(row.current_value(&s), delay);
        }
        s.set(Field::AutoShow, 0);
        assert!(content::apply_idle_mode(&mut s, 1000));
        assert!(
            !s.is_on(Field::AutoShow),
            "changing an active delay must not re-enable AutoShow"
        );
        let before = s.clone();
        assert!(!content::apply_idle_mode(&mut s, 123));
        assert_eq!(before, s);
        for (raw, shown) in [
            (0, 0),
            (2, 1),
            (999, 1),
            (1000, 1000),
            (45000, 30000),
            (600001, 600000),
        ] {
            s.quick_hide_auto_hide_on_idle = raw;
            assert_eq!(row.current_value(&s), shown);
        }
    }
    #[test]
    fn u2_page_bounds_fixed_nav_focus_gates_and_expander_anchors() -> Result<()> {
        let mut s = settings();
        for dpi in [96, 120, 144, 240] {
            let (w, h) = (sc(760.0, dpi), sc(520.0, dpi));
            for page in PAGES {
                let lay = layout_page(page, &s, dpi, w as f32, h as f32, 0)?;
                let targets = focus_targets_with(&s, &[], page, dpi, w, h, 0)?;
                for section in &lay.sections {
                    for row in &section.rows {
                        assert!(
                            row.x >= section.card.left && row.x + row.w <= section.card.right + 1.0
                        );
                        assert!(
                            row.y >= section.card.top && row.y + row.h <= section.card.bottom + 1.0
                        );
                        if row.row.kind == RowKind::TabStyleTile {
                            let measured = measure_text(
                                row.row.text,
                                kit::theme::font_family(),
                                scf(14.0, dpi),
                                400,
                            )?
                            .0;
                            assert!(measured <= row.w - scf(49.0, dpi));
                        }
                    }
                }
                for scroll in [0, sc(48.0, dpi), sc(180.0, dpi)] {
                    for nav in Page::ALL {
                        let (x, y, nw, nh) = nav_item_rect(nav.index(), dpi, h);
                        assert_eq!(
                            hit_test(&s, page, (x + nw / 2, y + nh / 2), dpi, w, h, scroll)?,
                            Hit::Nav(nav)
                        );
                    }
                    assert_eq!(focus_targets_with(&s, &[], page, dpi, w, h, scroll)?[0], targets[0]);
                }
                let before = layout_page(page, &s, dpi, w as f32, h as f32, sc(48.0, dpi))?;
                if let Some(row) = before
                    .sections
                    .iter()
                    .flat_map(|s| &s.rows)
                    .find(|r| r.row.kind == RowKind::Expander)
                {
                    let y = row.y;
                    toggle_expander(page, row.row.text);
                    let after = layout_page(page, &s, dpi, w as f32, h as f32, sc(48.0, dpi))?;
                    assert_eq!(
                        after
                            .sections
                            .iter()
                            .flat_map(|s| &s.rows)
                            .find(|r| r.row.kind == RowKind::Expander)
                            .unwrap()
                            .y,
                        y
                    );
                    toggle_expander(page, row.row.text);
                }
                // The same focus reveal math used by the shell always provides the 16-DIP margin.
                for (_, r) in targets.iter().skip(1) {
                    let scale = dpi as f32 / 96.0;
                    let dip = RectF::new(
                        r.left / scale,
                        r.top / scale,
                        r.right / scale,
                        r.bottom / scale,
                    );
                    let offset = kit::layout::reveal_focus(0.0, dip, 520.0, 10000.0, false);
                    if dip.bottom - dip.top <= 488.0 {
                        assert!(dip.bottom - offset <= 504.01 || offset == 0.0);
                    }
                }
            }
            // A show-gate inserts only below the unchanged hover row.
            s.set(Field::TabsMouseover, 0);
            let before = layout_page(Page::Tabs, &s, dpi, w as f32, h as f32, sc(80.0, dpi))?;
            s.set(Field::TabsMouseover, 1);
            let after = layout_page(Page::Tabs, &s, dpi, w as f32, h as f32, sc(80.0, dpi))?;
            for row in before.sections[2].rows.iter().take(3) {
                assert_eq!(
                    after.sections[2]
                        .rows
                        .iter()
                        .find(|r| r.row.bind == row.row.bind)
                        .unwrap()
                        .y,
                    row.y
                );
            }
            s.set(Field::QuickHideEnabled, 0);
            let lay = layout_page(Page::Hide, &s, dpi, w as f32, h as f32, 0)?;
            assert!(lay.sections[0].rows[0].enabled);
            let later = lay.sections.iter().flat_map(|s| &s.rows).find(|r| r.row.bind == Some(Field::AutoHideIdle)).unwrap();
            assert!(!later.enabled);
            s.set(Field::QuickHideEnabled, 1);
        }
        Ok(())
    }
    #[test]
    fn u2_layout_bindings_gates_and_dropdown_dimensions() -> Result<()> {
        let s = settings();
        let layout = content(Page::Layout);
        assert_eq!(layout.sections[0].gates, &[Gate::LayoutAuto]);
        assert_eq!(
            layout.sections[0]
                .rows
                .iter()
                .take(3)
                .map(|r| (r.bind, r.value))
                .collect::<Vec<_>>(),
            [
                (Some(Field::LayoutPreserve), 2),
                (Some(Field::LayoutPreserve), 1),
                (Some(Field::LayoutPreserve), 0)
            ]
        );
        let rows: Vec<_> = layout.sections.iter().flat_map(|s| &s.rows).collect();
        let swap = layout.sections.iter().find(|s| s.rows.iter().any(|r| r.button_text == Some("Swap"))).unwrap();
        assert!(swap.gates.contains(&Gate::MultiMonitor));
        assert!(!s.multi_monitor_options_visible(1));
        assert!(s.multi_monitor_options_visible(2));
        assert!(rows.iter().any(|r| r.range == Some((0, 100, 1))));
        for dpi in [96, 120, 144, 240] {
            for page in PAGES {
                let lay = layout_page(page, &s, dpi, scf(760.0, dpi), scf(520.0, dpi), 0)?;
                for row in lay
                    .sections
                    .iter()
                    .flat_map(|s| &s.rows)
                    .filter(|r| r.row.kind == RowKind::Dropdown)
                {
                    let r = control_rect(row, dpi)?;
                    let choices = combo_choices(
                        row.row.bind.unwrap(),
                        content::choice_value(&s, row.row.bind.unwrap()),
                    );
                    for (label, _) in &choices {
                        let measured =
                            measure_text(label, kit::theme::font_family(), scf(14.0, dpi), 400)?.0;
                        assert!(
                            measured + scf(32.0, dpi) <= r.right - r.left,
                            "dropdown clips {label} at {dpi}"
                        );
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn u2_golden_renders() -> Result<()> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/qa/settings-redesign/u2");
        std::fs::create_dir_all(&dir).unwrap();
        let s = settings();
        crate::settings::set_layout_flags(crate::settings::LayoutFlags {
            any_group_styled: true,
            any_group_blend: false,
            any_group_faded: false,
        });
        EXPANDERS.with(|e| e.borrow_mut().clear());
        for (name, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
            for dpi in [96, 120, 144, 240] {
                for page in PAGES {
                    let full_h =
                        content_height_with(&s, &[], page, dpi, sc(1000.0, dpi), sc(720.0, dpi))? as u32;
                    let mut full =
                        Surface::new(sc(1000.0, dpi) as u32, full_h.max(sc(720.0, dpi) as u32))?;
                    render_settings_editor(&mut full, &View {
                            page,
                            hover: None,
                            scroll: 0,
                        }, &s, &[], &theme, dpi, None)?;
                    full.save_png(
                        &dir.join(format!("{name}-{dpi}-{page:?}-full.png").to_lowercase()),
                    )?;
                    let mut state = s.clone();
                    match page {
                        Page::Welcome => state.set(Field::EnableCorral, 0),
                        Page::Tabs => state.set(Field::TabsStyle, 0),
                        Page::Hide => {
                            content::apply_idle_mode(&mut state, 120000);
                        }
                        Page::Peek => {
                            state.set(Field::HotkeysGlance, 0);
                            state.set(Field::HotCornerEnabled, 0);
                        }
                        Page::Pages => state.set(Field::SwipeEnabled, 0),
                        Page::Layout => state.set(Field::SnapEnabled, 0),
                        _ => {}
                    }
                    let scroll = Ok::<i32, windows::core::Error>(scroll_with_bottom_padding(content_height_with(&state, &[], page, dpi, sc(760.0, dpi), sc(520.0, dpi))?, sc(520.0, dpi), 0))?;
                    let mut surface = Surface::new(sc(760.0, dpi) as u32, sc(520.0, dpi) as u32)?;
                    render_settings_editor(&mut surface, &View {
                            page,
                            hover: None,
                            scroll,
                        }, &state, &[], &theme, dpi, None)?;
                    surface.save_png(
                        &dir.join(format!("{name}-{dpi}-{page:?}-state.png").to_lowercase()),
                    )?;
                    for (width, height, suffix) in
                        [(1000.0, 720.0, "default"), (760.0, 520.0, "minimum")]
                    {
                        let (w, h) = (sc(width, dpi), sc(height, dpi));
                        let max = Ok::<i32, windows::core::Error>(scroll_with_bottom_padding(content_height_with(&s, &[], page, dpi, w, h)?, h, 0))?;
                        for (position, scroll) in [("top", 0), ("bottom", max)] {
                            let mut surface = Surface::new(w as u32, h as u32)?;
                            render_settings_editor(&mut surface, &View {
                                    page,
                                    hover: None,
                                    scroll,
                                }, &s, &[], &theme, dpi, None)?;
                            surface.save_png(
                                &dir.join(
                                    format!("{name}-{dpi}-{page:?}-{suffix}-{position}.png")
                                        .to_lowercase(),
                                ),
                            )?;
                        }
                    }
                }
            }
        }
        crate::settings::set_layout_flags(crate::settings::LayoutFlags::default());
        Ok(())
    }
}
