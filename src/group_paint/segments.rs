//! Tabs with enough room share the title strip of their Corral in equal parts, each with its own buttons. Rounded
//! tabs are pills inside the strip, Segmented ones square cells that follow the pane's corners, Flat ones plain
//! text with a line under the open tab. Only Rounded has rounded tabs (user decision 2026-11-04).
use super::*;

pub const SEGMENT_GAP: f64 = 4.0;
pub const SEGMENT_TITLE_MIN: f64 = 48.0;

#[derive(Clone, Copy, Debug)]
pub struct SegmentInput {
    pub want: ButtonSet,
    pub folder: bool,
    pub text_w: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabSegment {
    pub hit: Rect,
    pub layout: TitleLayout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentPart { Title, Menu, Close, Up }

impl TabSegment {
    /// Disabled Up and invisible hover controls still reserve room, but are title hits.
    pub fn hit_test(&self, point: (i32, i32), buttons: bool, up_enabled: bool) -> Option<SegmentPart> {
        let inside = |r: Option<Rect>| r.is_some_and(|r| r.contains(point.0, point.1));
        if !self.hit.contains(point.0, point.1) { return None }
        Some(if buttons && inside(self.layout.menu) { SegmentPart::Menu }
            else if buttons && inside(self.layout.close) { SegmentPart::Close }
            else if up_enabled && inside(self.layout.up) { SegmentPart::Up }
            else { SegmentPart::Title })
    }
}

/// Equal widths, with remainder pixels distributed across the strip. A bar without room for its buttons plus 48 DIP
/// of text drops buttons in the strip order (close, Up, menu; user decision 2026-10-30); if even the bare title does
/// not fit, use the narrow cells of `tab_cells` instead.
pub fn tab_segments(strip: Rect, dpi: u32, style: u32, members: &[SegmentInput]) -> Option<Vec<TabSegment>> {
    let n = members.len();
    if n < 2 || strip.height() <= 0 { return None }
    let gap = px(if style == TABS_ROUNDED { SEGMENT_GAP } else { TAB_GAP }, dpi) as i64;
    let usable = strip.width() as i64 - gap * (n - 1) as i64;
    if usable <= 0 { return None }
    let mut out = Vec::with_capacity(n);
    for (i, member) in members.iter().enumerate() {
        let left = strip.left as i64 + usable * i as i64 / n as i64 + gap * i as i64;
        let right = strip.left as i64 + usable * (i + 1) as i64 / n as i64 + gap * i as i64;
        let hit = Rect::new(left as i32, strip.top, right as i32, strip.bottom);
        let folder_space = if member.folder { px(GLYPH, dpi) + px(TEXT_GAP, dpi) } else { 0 };
        let mut want = member.want;
        let layout = loop {
            let layout = layout_title(&TitleLayoutInput { strip: hit, dpi, want, folder: member.folder, text_w: member.text_w });
            if layout.span.1 - layout.span.0 - folder_space >= px(SEGMENT_TITLE_MIN, dpi) { break layout }
            if want.close { want.close = false } else if want.up { want.up = false } else if want.menu { want.menu = false } else { return None }
        };
        out.push(TabSegment { hit, layout });
    }
    Some(out)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SegmentChrome {
    pub layout: TitleLayout,
    pub hover: f64,
    pub buttons: f64,
    pub menu: ButtonState,
    pub up: ButtonState,
    pub close: ButtonState,
}

pub(super) fn has_segments(p: &PaintInputs) -> bool {
    p.strip.is_some() && p.tabs.as_ref().is_some_and(|t| (TABS_FLAT..=TABS_ROUNDED).contains(&t.style)
        && !t.tabs.is_empty() && t.tabs.iter().all(|t| t.segment.is_some()))
}

/// The blur mask: the whole pane, title strip included.
pub fn paint_mask(sink: &mut dyn Sink, p: &PaintInputs) -> Result<()> {
    sink.fill_shape(rectf(p.outer), [p.radius(); 4], rgba([255; 3], 255))
}

/// The shape a surface finish lights: the same geometry as [`paint_mask`].
pub fn finish_shape(p: &PaintInputs) -> crate::finish::Shape {
    crate::finish::Shape { rect: p.outer, radii: [p.radius(); 4], folded: p.folded, title_below: !p.strip_above }
}

/// Text, folder and buttons of each tab; its fill came with [`paint_tab_fills`].
pub(super) fn paint_segment_chrome(sink: &mut dyn Sink, p: &PaintInputs) -> Result<()> {
    let shown = if p.high_contrast.is_some() { 1.0 } else { p.fade * p.reveal.clamp(0.0, 1.0) };
    if shown <= 0.0 { return Ok(()) }
    for tab in p.tabs.as_ref().unwrap().tabs {
        let c = tab.segment.unwrap();
        let ink = tab_ink(p, tab);
        let mut layout = c.layout;
        layout.text = None;
        layout.folder = None;
        // The buttons follow the rules of a single title; the text is drawn here, so only its alpha tells an
        // open tab from the others.
        let child = PaintInputs {
            outer: tab.hit, strip: Some(tab.hit), strip_above: true, folded: true,
            dpi: p.dpi, square_edges: p.square_edges, body_rgb: p.body_rgb, fill_alpha: p.fill_alpha,
            shade: p.shade, outline: false, fade: p.fade, reveal: p.reveal, strip_hover: 0.0,
            text: TextMode::Custom(ink), backdrop_mean: p.backdrop_mean, title: "", weight: tab.weight,
            italic: tab.italic, layout, menu: c.menu, up: c.up, close: c.close, buttons: c.buttons,
            tabs: None, high_contrast: p.high_contrast.map(|h| HighContrast { window_text: ink, ..h }),
        };
        paint_title_chrome(sink, &child)?;
        let color = rgba(ink, apply_fade(tab_text_alpha(tab, p.high_contrast.is_some()), shown));
        if let Some(folder) = c.layout.folder { sink.glyph(Glyph::Folder, rectf(folder), glyph_px(p.dpi), color)?; }
        if let Some(text) = c.layout.text {
            paint_title_text(sink, &tab.title, text, p.dpi, &TitleFont { weight: tab.weight, italic: tab.italic, ..p.font() }, color, Align::Left)?;
        }
    }
    Ok(())
}
