//! Small moving pictures: a miniature desktop with a pointer that shows what a setting or a gesture does, in place
//! of a text that tells it. Every picture is drawn from its time alone, on a canvas of 160 x 90 units
//! ([`Scene::small`] ones: 40 x 25), so it can stand still ([`Scene::rest`]) or play.
//!
//! One picture of a page moves at a time: the one under the pointer, else each in turn ([`Stage`]).

use crate::render::{Ctx, RectF, Rgba};
use windows::core::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    Draw, Rename, Move,
    FoldHover, FoldPause, FoldClick,
    HideAll, HideLoose, HideCorrals,
    TabDrop, TabOut, TabSwap,
    RangePull, RangeCarry, RangeApp,
    SlideOff, Slide, Bounce,
    GateMake, GateOpen, GateSize, GateGather,
    GlancePress, GlanceHold, GlanceCorner,
    EachSetup, ScaleToFit, KeepPlace,
    // beside a row
    TitleClick, DockTop, ParentView,
    DropOn, Ask, TabHover, TabDelay, TabColor,
    Idle, ClickShows, DropShows, StartShows, Bars, Keys,
    EdgePull, Fingers, AltKeys, MiddleDrag, BothDrag, SlideShows,
    Tray, Corner, KeepOpen, HoldKeys,
    Snap, Gap, Cells, Align, Spacing,
}

const WHITE: Rgba = Rgba::new(244, 245, 250, 255);
const ACCENT: Rgba = Rgba::new(240, 178, 92, 255);
const PANE: Rgba = Rgba::new(19, 21, 40, 205);
const EDGE: Rgba = Rgba::new(255, 255, 255, 58);
const ICONS: [Rgba; 5] = [
    Rgba::new(232, 99, 90, 255), Rgba::new(242, 190, 84, 255), Rgba::new(88, 182, 166, 255), Rgba::new(241, 241, 245, 255), Rgba::new(111, 168, 245, 255),
];

fn faded(c: Rgba, a: f32) -> Rgba { Rgba::new(c.r, c.g, c.b, (c.a as f32 * a.clamp(0.0, 1.0)).round() as u8) }

/// 0 before `a`, 1 after `b`, softly between.
fn ease(t: f32, a: f32, b: f32) -> f32 {
    let p = ((t - a) / (b - a).max(1.0)).clamp(0.0, 1.0);
    p * p * (3.0 - 2.0 * p)
}
/// There from `a` and back from `b`, each in `d` ms.
fn stay(t: f32, a: f32, b: f32, d: f32) -> f32 { ease(t, a, a + d) - ease(t, b, b + d) }
fn mix(a: f32, b: f32, p: f32) -> f32 { a + (b - a) * p }
/// The place on a path of `(time, x, y)` stops.
fn along(t: f32, stops: &[(f32, f32, f32)]) -> (f32, f32) {
    let first = stops[0];
    if t <= first.0 { return (first.1, first.2) }
    for pair in stops.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if t < b.0 {
            let p = ease(t, a.0, b.0);
            return (mix(a.1, b.1, p), mix(a.2, b.2, p));
        }
    }
    let last = stops[stops.len() - 1];
    (last.1, last.2)
}

/// The canvas: `k` pixels per unit from `o`.
struct Pen<'a> {
    ctx: &'a Ctx<'a>,
    o: (f32, f32),
    k: f32,
}

impl Pen<'_> {
    fn at(&self, x: f32, y: f32) -> (f32, f32) { (self.o.0 + x * self.k, self.o.1 + y * self.k) }
    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> RectF {
        let ((l, t), (r, b)) = (self.at(x, y), self.at(x + w, y + h));
        RectF::new(l.round(), t.round(), r.round().max(l.round() + 1.0), b.round().max(t.round() + 1.0))
    }
    fn fill(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, c: Rgba) -> Result<()> {
        if c.a == 0 || w <= 0.0 || h <= 0.0 { return Ok(()) }
        self.ctx.fill_rounded_rect(self.rect(x, y, w, h), radius * self.k, c)
    }
    fn outline(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, width: f32, c: Rgba) -> Result<()> {
        if c.a == 0 || w <= 0.0 || h <= 0.0 { return Ok(()) }
        self.ctx.stroke_rounded_rect(self.rect(x, y, w, h), radius * self.k, (width * self.k).max(1.0).round(), c)
    }
    fn line(&self, a: (f32, f32), b: (f32, f32), width: f32, c: Rgba) -> Result<()> {
        if c.a == 0 { return Ok(()) }
        self.ctx.stroke_line(self.at(a.0, a.1), self.at(b.0, b.1), (width * self.k).max(1.0), c)
    }

    /// A Corral with its name as a bar.
    fn pane(&self, x: f32, y: f32, w: f32, h: f32, name: f32, a: f32) -> Result<()> {
        self.fill(x, y, w, h, 3.5, faded(PANE, a))?;
        self.outline(x, y, w, h, 3.5, 0.7, faded(EDGE, a))?;
        self.fill(x + 5.0, y + 5.0, name.min(w - 10.0), 2.4, 1.2, faded(WHITE, a * 0.92))
    }
    fn icon(&self, x: f32, y: f32, size: f32, n: usize, a: f32) -> Result<()> {
        self.fill(x, y, size, size, size * 0.24, faded(ICONS[n % ICONS.len()], a))
    }
    /// `count` icons in rows inside a Corral of width `w`.
    fn icons(&self, x: f32, y: f32, w: f32, count: usize, first: usize, a: f32) -> Result<()> {
        let columns = (((w - 6.0) / 13.0) as usize).max(1);
        for i in 0..count {
            self.icon(x + 5.0 + (i % columns) as f32 * 13.0, y + 13.0 + (i / columns) as f32 * 13.0, 8.0, first + i, a)?;
        }
        Ok(())
    }
    fn folder(&self, x: f32, y: f32, size: f32, a: f32) -> Result<()> {
        let c = Rgba::new(248, 200, 96, 255);
        self.fill(x, y, size * 0.5, size * 0.3, size * 0.1, faded(Rgba::new(226, 166, 60, 255), a))?;
        self.fill(x, y + size * 0.14, size, size * 0.68, size * 0.12, faded(c, a))
    }
    fn pointer_sized(&self, x: f32, y: f32, s: f32) -> Result<()> {
        const ARROW: [(f32, f32); 7] = [(0.0, 0.0), (0.0, 11.6), (2.7, 9.2), (4.5, 13.2), (6.6, 12.3), (4.8, 8.4), (8.4, 8.2)];
        let points = ARROW.map(|(px, py)| self.at(x + px * s, y + py * s));
        self.ctx.fill_polygon(&points, WHITE, (0.9 * s * self.k).max(1.0), Rgba::new(20, 20, 30, 255))
    }
    fn pointer(&self, at: (f32, f32)) -> Result<()> { self.pointer_sized(at.0, at.1, 1.0) }
    /// The wave of a click made at `from`.
    fn click(&self, t: f32, from: f32, at: (f32, f32)) -> Result<()> {
        let p = (t - from) / 380.0;
        if !(0.0..1.0).contains(&p) { return Ok(()) }
        let r = 3.0 + 6.5 * p;
        self.outline(at.0 - r, at.1 - r, r * 2.0, r * 2.0, r, 1.3, faded(ACCENT, 1.0 - p * p))
    }
    /// A circle that fills while something waits.
    fn wait(&self, p: f32, at: (f32, f32), r: f32) -> Result<()> {
        if p <= 0.0 || p >= 1.0 { return Ok(()) }
        let point = |i: f32| { let a = i / 28.0 * std::f32::consts::TAU; (at.0 + a.sin() * r, at.1 - a.cos() * r) };
        for i in 0..28 { self.line(point(i as f32), point(i as f32 + 1.0), 1.5, faded(WHITE, 0.25))?; }
        for i in 0..(28.0 * p) as usize { self.line(point(i as f32), point(i as f32 + 1.0), 1.7, ACCENT)?; }
        Ok(())
    }
    /// A key; `down` 0..=1.
    fn key(&self, x: f32, y: f32, w: f32, label: &str, down: f32) -> Result<()> {
        let y = y + down * 1.4;
        self.fill(x, y + 1.6 * (1.0 - down), w, 12.0, 2.6, Rgba::new(120, 124, 150, 255))?;
        self.fill(x, y, w, 12.0, 2.6, if down > 0.5 { ACCENT } else { WHITE })?;
        if label.is_empty() { return Ok(()) }
        let style = super::style(super::kit::theme::font_family(), 7.0 * self.k, 600, Rgba::new(28, 30, 48, 255), crate::render::Align::Center);
        self.ctx.draw_text_cached(label, self.rect(x, y, w, 12.0), &style)
    }
    /// An app's window.
    fn window(&self, x: f32, y: f32, w: f32, h: f32, a: f32) -> Result<()> {
        self.fill(x, y, w, h, 2.6, faded(Rgba::new(226, 229, 240, 255), a))?;
        self.fill(x, y, w, 7.0, 2.6, faded(Rgba::new(188, 194, 214, 255), a))?;
        for i in 0..3 { self.fill(x + 5.0, y + 13.0 + i as f32 * 7.0, w * [0.6, 0.75, 0.45][i], 2.4, 1.2, faded(Rgba::new(168, 174, 198, 255), a))?; }
        Ok(())
    }
    fn mouse(&self, x: f32, y: f32, s: f32, left: bool, wheel: bool, right: bool) -> Result<()> {
        let (dim, on) = (Rgba::new(255, 255, 255, 70), ACCENT);
        self.fill(x, y, 12.0 * s, 17.0 * s, 6.0 * s, dim)?;
        self.outline(x, y, 12.0 * s, 17.0 * s, 6.0 * s, 1.1 * s, WHITE)?;
        if left { self.fill(x + 2.0 * s, y + 2.6 * s, 3.0 * s, 5.6 * s, 1.4 * s, on)?; }
        if right { self.fill(x + 7.0 * s, y + 2.6 * s, 3.0 * s, 5.6 * s, 1.4 * s, on)?; }
        self.fill(x + 5.0 * s, y + 3.2 * s, 2.0 * s, 4.6 * s, 1.0 * s, if wheel { on } else { WHITE })
    }

    /// The two desktops that the Range pictures slide between, `s` pages along.
    fn ranges(&self, s: f32) -> Result<()> {
        let a = -160.0 * s;
        self.pane(a + 14.0, 14.0, 60.0, 44.0, 22.0, 1.0)?;
        self.icons(a + 14.0, 14.0, 60.0, 6, 0, 1.0)?;
        for i in 0..3 { self.icon(a + 92.0 + i as f32 * 18.0, 18.0, 9.0, i + 3, 1.0)?; }
        let b = a + 160.0;
        self.pane(b + 18.0, 12.0, 50.0, 52.0, 16.0, 1.0)?;
        self.icons(b + 18.0, 12.0, 50.0, 5, 3, 1.0)?;
        self.pane(b + 78.0, 12.0, 62.0, 30.0, 28.0, 1.0)?;
        self.icons(b + 78.0, 12.0, 62.0, 3, 1, 1.0)?;
        for i in 0..2 {
            let on = (1.0 - (s.clamp(0.0, 1.0) - i as f32).abs()).max(0.0);
            self.fill(75.0 + i as f32 * 7.0 - on, 81.0 - on * 0.5, 3.0 + on * 2.0, 3.0 + on, 2.0, faded(WHITE, 0.4 + 0.6 * on))?;
        }
        Ok(())
    }
    /// Two windows over two Corrals, which come up by `up`.
    fn glance(&self, up: f32) -> Result<()> {
        self.window(16.0, 10.0, 74.0, 50.0, 1.0)?;
        self.window(72.0, 20.0, 74.0, 46.0, 1.0)?;
        self.fill(0.0, 0.0, 160.0, 90.0, 5.0, Rgba::new(16, 18, 36, (up * 120.0) as u8))?;
        if up <= 0.0 { return Ok(()) }
        let y = 6.0 * (1.0 - up);
        let solid = |x, y, w, h| self.fill(x, y, w, h, 3.5, faded(Rgba::new(30, 33, 58, 255), up));
        solid(24.0, 14.0 + y, 50.0, 46.0)?;
        self.pane(24.0, 14.0 + y, 50.0, 46.0, 20.0, up)?;
        self.icons(24.0, 14.0 + y, 50.0, 5, 0, up)?;
        solid(84.0, 20.0 + y, 52.0, 34.0)?;
        self.pane(84.0, 20.0 + y, 52.0, 34.0, 26.0, up)?;
        self.icons(84.0, 20.0 + y, 52.0, 3, 2, up)
    }
    /// A Corral of three tabs, `lit` in front; each tab is `(left, icon colour)`.
    fn tabbed(&self, x: f32, y: f32, w: f32, h: f32, tabs: &[(f32, usize)], tab: f32, lit: usize) -> Result<()> {
        self.fill(x, y, w, h, 3.5, PANE)?;
        self.outline(x, y, w, h, 3.5, 0.7, EDGE)?;
        for (i, &(left, color)) in tabs.iter().enumerate() {
            if i == lit { self.fill(x + left + 1.6, y + 1.6, tab - 3.2, 8.6, 2.4, Rgba::new(255, 255, 255, 48))?; }
            self.fill(x + left + 5.0, y + 5.0, 4.0, 2.4, 1.2, ICONS[color])?;
            self.fill(x + left + 10.5, y + 5.0, tab - 15.0, 2.4, 1.2, faded(WHITE, if i == lit { 0.95 } else { 0.5 }))?;
        }
        Ok(())
    }
    /// A screen of `w` x `h` around the middle with its Corrals; `places` are `(x, y, w, h)` on it.
    fn screen(&self, w: f32, h: f32, places: &[(f32, f32, f32, f32)]) -> Result<()> {
        let (x, y) = (80.0 - w / 2.0, 40.0 - h / 2.0);
        self.fill(74.0, y + h, 12.0, 8.0, 0.0, Rgba::new(30, 32, 52, 255))?;
        self.fill(64.0, y + h + 7.0, 32.0, 2.6, 1.3, Rgba::new(30, 32, 52, 255))?;
        self.fill(x - 2.6, y - 2.6, w + 5.2, h + 5.2, 4.0, Rgba::new(30, 32, 52, 255))?;
        self.ctx.fill_horizontal_gradient(self.rect(x, y, w, h), &[(0.0, Rgba::new(70, 108, 178, 255)), (1.0, Rgba::new(160, 96, 160, 255))], 2.0 * self.k)?;
        let shown = |a: f32| places.iter().enumerate().try_for_each(|(i, &(px, py, pw, ph))| {
            self.pane(x + px, y + py, pw, ph, pw * 0.4, a)?;
            let s = (pw * 0.2).min(7.0);
            for n in 0..3 { self.icon(x + px + pw * (0.12 + n as f32 * 0.28), y + py + 11.0, s, n + i, a)?; }
            Ok(())
        });
        // what hangs off the screen is only hinted at
        shown(0.3)?;
        self.ctx.with_clip(self.rect(x, y, w, h), |_| shown(1.0))
    }
}

impl Scene {
    /// Drawn beside a row, standing still.
    pub fn small(self) -> bool { self as u8 >= Scene::TitleClick as u8 }

    /// One round, in ms.
    pub fn length(self) -> f32 {
        use Scene::*;
        match self {
            Draw => 3900.0, Rename => 4300.0, Move => 4200.0,
            FoldHover => 3600.0, FoldPause => 4400.0, FoldClick => 4200.0,
            HideAll | HideLoose | HideCorrals => 4300.0,
            TabDrop | TabOut => 3800.0, TabSwap => 3400.0,
            RangePull => 4300.0, RangeCarry => 4400.0, RangeApp => 4600.0,
            SlideOff | Slide | Bounce => 3000.0,
            GateMake => 3800.0, GateOpen => 4200.0, GateSize => 3600.0, GateGather => 4200.0,
            GlancePress | GlanceHold | GlanceCorner => 4200.0,
            EachSetup | ScaleToFit | KeepPlace => 4400.0,
            _ => 0.0,
        }
    }

    /// The moment that says most, shown while the picture stands still.
    pub fn rest(self) -> f32 {
        use Scene::*;
        match self {
            Draw => 1430.0, Rename => 1420.0, Move => 1150.0,
            FoldHover => 1500.0, FoldPause => 1250.0, FoldClick => 1460.0,
            HideAll | HideLoose | HideCorrals => 2000.0,
            TabDrop => 1350.0, TabOut => 1500.0, TabSwap => 1300.0,
            RangePull => 1150.0, RangeCarry => 1700.0, RangeApp => 2300.0,
            SlideOff => 0.0, Slide => 780.0, Bounce => 905.0,
            GateMake => 1300.0, GateOpen => 930.0, GateSize => 1700.0, GateGather => 2300.0,
            GlancePress | GlanceHold => 1500.0, GlanceCorner => 1180.0,
            EachSetup | ScaleToFit | KeepPlace => 2000.0,
            _ => 0.0,
        }
    }

    /// Height for a width.
    pub fn height(self, width: f32) -> f32 { (width * if self.small() { 25.0 / 40.0 } else { 90.0 / 160.0 }).round() }

    /// Draw the moment `at` (ms) into `rect`.
    pub fn draw(self, ctx: &Ctx, rect: RectF, at: f32) -> Result<()> {
        let units = if self.small() { 40.0 } else { 160.0 };
        let k = (rect.right - rect.left) / units;
        let round = if self.small() { 4.0 } else { 5.0 } * k;
        ctx.fill_horizontal_gradient(rect, &[(0.0, Rgba::new(44, 72, 128, 255)), (0.55, Rgba::new(74, 62, 124, 255)), (1.0, Rgba::new(122, 74, 118, 255))], round)?;
        ctx.with_clip(rect, |ctx| self.paint(&Pen { ctx, o: (rect.left, rect.top), k }, at))
    }

    fn paint(self, p: &Pen, t: f32) -> Result<()> {
        use Scene::*;
        match self {
            Draw => {
                let (from, to) = ((36.0, 16.0), (122.0, 70.0));
                let at = along(t, &[(0.0, 18.0, 56.0), (450.0, from.0, from.1), (550.0, from.0, from.1), (1550.0, to.0, to.1), (2700.0, to.0, to.1), (3500.0, 140.0, 40.0)]);
                if (450.0..1700.0).contains(&t) {
                    let (w, h) = (at.0 - from.0, at.1 - from.1);
                    p.fill(from.0, from.1, w, h, 3.5, Rgba::new(255, 255, 255, 40))?;
                    p.outline(from.0, from.1, w, h, 3.5, 1.0, ACCENT)?;
                }
                let born = ease(t, 1650.0, 1950.0);
                p.pane(from.0, from.1, 86.0, 54.0, 30.0 * ease(t, 1900.0, 2300.0), born)?;
                for i in 0..5 {
                    let a = ease(t, 2250.0 + i as f32 * 130.0, 2500.0 + i as f32 * 130.0);
                    p.icon(from.0 + 6.0 + i as f32 * 15.0, from.1 + 16.0 - 4.0 * (1.0 - a), 10.0, i, a)?;
                }
                p.click(t, 450.0, from)?;
                p.pointer(at)
            }
            Rename => {
                let (x, y) = (34.0, 14.0);
                let typed = (ease(t, 1900.0, 2900.0) * 9.0).floor() * 4.6;
                let name = if t < 1650.0 { 18.0 } else { typed.max(0.01) };
                p.pane(x, y, 92.0, 58.0, name, 1.0)?;
                p.icons(x, y, 92.0, 5, 1, 1.0)?;
                if (1650.0..3300.0).contains(&t) {
                    p.outline(x + 3.0, y + 2.4, 60.0, 7.6, 1.8, 0.8, ACCENT)?;
                    if (t / 260.0) as i32 % 2 == 0 { p.fill(x + 6.0 + typed, y + 3.8, 0.9, 4.8, 0.0, WHITE)?; }
                }
                let menu = stay(t, 720.0, 1560.0, 130.0);
                if menu > 0.0 {
                    p.fill(62.0, 22.0, 44.0, 30.0, 3.0, faded(Rgba::new(38, 41, 66, 255), menu))?;
                    p.outline(62.0, 22.0, 44.0, 30.0, 3.0, 0.7, faded(EDGE, menu))?;
                    if t > 1150.0 { p.fill(64.0, 32.0, 40.0, 9.0, 2.0, faded(ACCENT, menu * 0.85))?; }
                    for i in 0..3 { p.fill(68.0, 27.0 + i as f32 * 8.6, [24.0, 28.0, 18.0][i], 2.2, 1.1, faded(WHITE, menu * 0.9))?; }
                }
                let at = along(t, &[(0.0, 120.0, 76.0), (600.0, 58.0, 20.0), (800.0, 58.0, 20.0), (1250.0, 74.0, 36.0), (1700.0, 74.0, 36.0), (2200.0, 128.0, 70.0)]);
                p.click(t, 650.0, (58.0, 20.0))?;
                p.click(t, 1480.0, (74.0, 36.0))?;
                p.pointer(at)
            }
            Move => {
                let m = ease(t, 550.0, 1600.0);
                let (x, y) = (mix(14.0, 52.0, m), mix(12.0, 24.0, m));
                let r = ease(t, 2300.0, 3100.0);
                let (w, h) = (mix(56.0, 84.0, r), mix(46.0, 56.0, r));
                p.pane(x, y, w, h, 24.0, 1.0)?;
                p.icons(x, y, w, 6, 0, 1.0)?;
                let at = if t < 1700.0 { let a = along(t, &[(0.0, 80.0, 70.0), (450.0, 34.0, 18.0)]); (a.0 + (x - 14.0), a.1 + (y - 12.0)) }
                    else { along(t, &[(1700.0, 72.0, 30.0), (2200.0, 108.0, 70.0), (2300.0, 108.0, 70.0), (3100.0, 136.0, 80.0)]) };
                p.click(t, 450.0, (34.0, 18.0))?;
                p.click(t, 2200.0, (108.0, 70.0))?;
                p.pointer(at)
            }
            FoldHover | FoldPause | FoldClick => {
                let (opens, closes) = match self { FoldHover => (700.0, 2500.0), FoldPause => (1650.0, 3300.0), _ => (1450.0, 3100.0) };
                let open = stay(t, opens, closes, 260.0);
                p.pane(32.0, 14.0, 96.0, mix(12.4, 58.0, open), 32.0, 1.0)?;
                if open > 0.3 { p.icons(32.0, 14.0, 96.0, 10, 0, (open - 0.3) / 0.7)?; }
                let title = (78.0, 20.0);
                let at = along(t, &[(0.0, 20.0, 74.0), (650.0, title.0, title.1), (closes - 450.0, title.0, title.1), (closes + 50.0, 146.0, 74.0)]);
                if self == FoldPause { p.wait((t - 700.0) / 950.0, (title.0 + 3.0, title.1 + 22.0), 6.0)?; }
                if self == FoldClick { p.click(t, 1330.0, title)?; }
                p.pointer(at)
            }
            HideAll | HideLoose | HideCorrals => {
                let gone = stay(t, 900.0, 3000.0, 300.0);
                let (corral, loose) = (if self == HideLoose { 0.0 } else { gone }, if self == HideCorrals { 0.0 } else { gone });
                let (corral, loose) = (1.0 - corral * 0.88, 1.0 - loose * 0.88);
                p.pane(14.0, 14.0, 66.0, 48.0, 24.0, corral)?;
                p.icons(14.0, 14.0, 66.0, 6, 0, corral)?;
                for i in 0..4 {
                    let (x, y) = (100.0 + (i % 2) as f32 * 24.0, 16.0 + (i / 2) as f32 * 24.0);
                    p.icon(x, y, 10.0, i + 2, loose)?;
                    p.fill(x - 2.0, y + 13.0, 14.0, 2.2, 1.1, faded(WHITE, loose * 0.8))?;
                }
                let at = along(t, &[(0.0, 130.0, 80.0), (600.0, 88.0, 70.0)]);
                for from in [680.0, 860.0, 2780.0, 2960.0] { p.click(t, from, (88.0, 70.0))?; }
                p.pointer(at)
            }
            TabDrop | TabOut => {
                // the same picture, played either way
                let real = t;
                let t = if self == TabOut { 3400.0 - t } else { t };
                let joined = t > 1800.0;
                let m = ease(t, 600.0, 1700.0);
                let (x, y) = (mix(92.0, 40.0, m), mix(34.0, 20.0, m));
                if joined {
                    p.tabbed(16.0, 16.0, 78.0, 52.0, &[(0.0, 0), (39.0, 2)], 39.0, 1)?;
                    p.icons(16.0, 16.0, 78.0, 4, 2, 1.0)?;
                } else {
                    p.pane(16.0, 16.0, 78.0, 52.0, 22.0, 1.0)?;
                    p.icons(16.0, 16.0, 78.0, 7, 0, 1.0)?;
                    if m > 0.7 { p.outline(16.0, 16.0, 78.0, 52.0, 3.5, 1.2, ACCENT)?; }
                    p.pane(x, y, 54.0, 42.0, 18.0, 1.0)?;
                    p.icons(x, y, 54.0, 4, 2, 1.0)?;
                }
                let at = if (550.0..1800.0).contains(&t) { (x + 26.0, y + 6.0) } else { along(t, &[(0.0, 134.0, 78.0), (550.0, 118.0, 40.0), (1800.0, 66.0, 26.0), (2200.0, 66.0, 26.0), (2900.0, 128.0, 72.0)]) };
                p.click(real, if self == TabOut { 1250.0 } else { 550.0 }, at)?;
                p.pointer(at)
            }
            TabSwap => {
                let m = stay(t, 500.0, 2700.0, 0.0) * ease(t, 550.0, 1700.0);
                let first = 60.0 * m;
                let (second, third) = (30.0 - 30.0 * ease(m, 0.25, 0.26), 60.0 - 30.0 * ease(m, 0.75, 0.76));
                p.tabbed(35.0, 12.0, 90.0, 46.0, &[(second, 1), (third, 2), (first, 0)], 30.0, 2)?;
                p.icons(35.0, 12.0, 90.0, 6, 0, 1.0)?;
                p.key(16.0, 68.0, 30.0, "Shift", stay(t, 350.0, 2000.0, 80.0))?;
                let at = if (500.0..1750.0).contains(&t) { (52.0 + first, 18.0) } else { along(t, &[(0.0, 90.0, 72.0), (500.0, 52.0, 18.0), (1750.0, 112.0, 18.0), (2600.0, 128.0, 66.0)]) };
                p.click(t, 480.0, (52.0, 18.0))?;
                p.pointer(at)
            }
            RangePull => {
                let s = ease(t, 650.0, 1650.0) - ease(t, 2750.0, 3750.0);
                p.ranges(s)?;
                let at = along(t, &[(0.0, 120.0, 72.0), (550.0, 154.0, 52.0), (650.0, 154.0, 52.0), (1650.0, 10.0, 52.0), (1900.0, 10.0, 52.0), (2650.0, 3.0, 52.0), (2750.0, 3.0, 52.0), (3750.0, 148.0, 52.0)]);
                p.click(t, 580.0, (154.0, 52.0))?;
                p.click(t, 2680.0, (3.0, 52.0))?;
                p.pointer(at)
            }
            RangeCarry => {
                let s = ease(t, 2050.0, 2500.0);
                p.ranges(s)?;
                let at = along(t, &[(0.0, 60.0, 80.0), (500.0, 132.0, 24.0), (600.0, 132.0, 24.0), (1200.0, 151.0, 46.0), (2500.0, 151.0, 46.0), (3100.0, 118.0, 64.0), (3500.0, 118.0, 64.0), (4000.0, 140.0, 78.0)]);
                if t < 600.0 { p.icon(127.0 - 160.0 * s, 17.0, 11.0, 0, 1.0)?; } else {
                    let held = if t < 3150.0 { at } else { (118.0, 64.0) };
                    p.icon(held.0 - 5.0, held.1 - 6.0, 11.0, 0, 1.0)?;
                }
                p.wait((t - 1200.0) / 850.0, (138.0, 40.0), 6.0)?;
                p.click(t, 530.0, (132.0, 24.0))?;
                p.pointer(at)
            }
            RangeApp => {
                p.ranges(stay(t, 1300.0, 3400.0, 500.0))?;
                let a = stay(t, 850.0, 3050.0, 250.0);
                let (w, h) = (mix(40.0, 66.0, a), mix(26.0, 42.0, a));
                let (x, y) = (80.0 - w / 2.0, 46.0 - h / 2.0);
                p.fill(x, y, w, h, 3.0, faded(Rgba::new(16, 18, 30, 255), a))?;
                p.outline(x, y, w, h, 3.0, 0.8, faded(EDGE, a))?;
                p.fill(x + w / 2.0 - 13.0, y + h / 2.0 - 7.0, 26.0, 14.0, 6.5, faded(ICONS[4], a))?;
                p.fill(x + w / 2.0 - 9.0, y + h / 2.0 - 1.0, 6.0, 2.0, 0.8, faded(WHITE, a))?;
                p.fill(x + w / 2.0 - 7.0, y + h / 2.0 - 3.0, 2.0, 6.0, 0.8, faded(WHITE, a))?;
                for d in [4.0, 7.5] { p.fill(x + w / 2.0 + d, y + h / 2.0 - 1.5, 3.0, 3.0, 1.5, faded(WHITE, a))?; }
                let at = along(t, &[(0.0, 120.0, 76.0), (450.0, 96.0, 24.0), (900.0, 96.0, 24.0), (1500.0, 134.0, 72.0)]);
                for from in [500.0, 660.0] { p.click(t, from, (96.0, 24.0))?; }
                p.pointer(at)
            }
            SlideOff | Slide | Bounce => {
                let go = |from: f32| match self {
                    SlideOff => if t >= from { 1.0 } else { 0.0 },
                    Slide => ease(t, from, from + 360.0),
                    _ => {
                        let q = ((t - from) / 520.0).clamp(0.0, 1.0) - 1.0;
                        1.0 + 2.6 * q * q * q + 1.6 * q * q
                    }
                };
                p.ranges(go(600.0) - go(2000.0))
            }
            GateMake => {
                let at = along(t, &[(0.0, 60.0, 78.0), (500.0, 28.0, 26.0), (650.0, 28.0, 26.0), (1600.0, 92.0, 30.0), (2100.0, 92.0, 30.0), (2900.0, 138.0, 78.0)]);
                p.folder(20.0, 16.0, 16.0, 1.0)?;
                p.fill(20.0, 33.0, 16.0, 2.2, 1.1, faded(WHITE, 0.8))?;
                let made = ease(t, 1700.0, 1950.0);
                p.pane(66.0, 14.0, 78.0, 56.0, 0.01, made)?;
                p.folder(71.0, 17.5, 7.0, made)?;
                p.fill(81.0, 19.0, 28.0, 2.4, 1.2, faded(WHITE, made))?;
                for i in 0..7 { p.icon(71.0 + (i % 5) as f32 * 13.0, 28.0 + (i / 5) as f32 * 13.0, 8.0, i, ease(t, 1950.0 + i as f32 * 60.0, 2150.0 + i as f32 * 60.0))?; }
                if (600.0..1700.0).contains(&t) { p.folder(at.0 - 6.0, at.1 - 6.0, 14.0, 0.85)?; }
                p.key(16.0, 66.0, 24.0, "Alt", stay(t, 800.0, 2000.0, 80.0))?;
                p.click(t, 560.0, (28.0, 26.0))?;
                p.pointer(at)
            }
            GateOpen => {
                let s = stay(t, 1050.0, 2950.0, 240.0);
                let (x, y, w, h) = (28.0, 12.0, 104.0, 64.0);
                p.pane(x, y, w, h, 0.01, 1.0)?;
                p.fill(x + 13.0, y + 5.0, mix(26.0, 38.0, s), 2.4, 1.2, WHITE)?;
                if s > 0.5 { p.line((x + 8.0, y + 4.0), (x + 5.6, y + 6.2), 1.2, WHITE)?; p.line((x + 5.6, y + 6.2), (x + 8.0, y + 8.4), 1.2, WHITE)?; } else { p.folder(x + 4.6, y + 3.4, 6.6, 1.0)?; }
                p.ctx.with_clip(p.rect(x + 1.0, y + 11.0, w - 2.0, h - 12.0), |_| {
                    for i in 0..5 {
                        let (ix, iy) = (x + 8.0 + (i % 4) as f32 * 24.0 - w * s, y + 15.0 + (i / 4) as f32 * 23.0);
                        if i < 3 { p.folder(ix, iy, 15.0, 1.0)?; } else { p.icon(ix + 1.0, iy, 12.0, i, 1.0)?; }
                    }
                    for i in 0..8 { p.icon(x + 9.0 + (i % 4) as f32 * 24.0 + w * (1.0 - s), y + 15.0 + (i / 4) as f32 * 23.0, 12.0, i + 1, 1.0)?; }
                    Ok(())
                })?;
                let at = along(t, &[(0.0, 120.0, 82.0), (600.0, 68.0, 36.0), (1500.0, 68.0, 36.0), (2500.0, 35.0, 18.0), (3100.0, 35.0, 18.0), (3900.0, 110.0, 80.0)]);
                for from in [700.0, 860.0] { p.click(t, from, (68.0, 36.0))?; }
                p.click(t, 2800.0, (35.0, 18.0))?;
                p.pointer(at)
            }
            GateSize => {
                let s = stay(t, 700.0, 2300.0, 700.0);
                p.pane(30.0, 10.0, 100.0, 50.0, 26.0, 1.0)?;
                let size = mix(7.0, 13.4, s);
                for i in 0..5 { p.icon(36.0 + i as f32 * (size + 5.0) , 24.0, size, i, 1.0)?; }
                p.key(44.0, 68.0, 26.0, "Ctrl", stay(t, 450.0, 3100.0, 80.0))?;
                let turning = (600.0..1450.0).contains(&t) || (2200.0..3050.0).contains(&t);
                p.mouse(92.0, 65.0, 1.1, false, turning, false)?;
                let up = t < 1850.0;
                let (tip, side) = if up { (68.0, 71.5) } else { (80.0, 76.5) };
                let c = if turning { ACCENT } else { faded(WHITE, 0.5) };
                p.line((110.0, side), (113.5, tip), 1.4, c)?;
                p.line((113.5, tip), (117.0, side), 1.4, c)
            }
            GateGather => {
                // the files of two folders come together in one Gate
                p.pane(70.0, 12.0, 76.0, 66.0, 0.01, 1.0)?;
                p.folder(75.0, 15.5, 7.0, 1.0)?;
                p.fill(85.0, 17.0, 28.0, 2.4, 1.2, WHITE)?;
                for (n, y) in [(0, 16.0), (1, 50.0)] {
                    let lit = stay(t, 300.0 + n as f32 * 900.0, 1300.0 + n as f32 * 900.0, 200.0);
                    p.outline(12.0, y - 4.0, 32.0, 28.0, 3.0, 1.2, faded(ACCENT, lit))?;
                    p.folder(18.0, y, 20.0, 1.0)?;
                    p.fill(18.0, y + 19.0, 20.0, 2.2, 1.1, faded(WHITE, 0.8))?;
                }
                for i in 0..8 {
                    // every other file is from the second folder; it lands between those of the first
                    let second = i % 2 == 1;
                    let from = 500.0 + if second { 900.0 } else { 0.0 } + i as f32 * 50.0;
                    let go = ease(t, from, from + 420.0);
                    let back = 1.0 - ease(t, 3700.0, 4000.0);
                    let (x, y) = (77.0 + (i % 4) as f32 * 16.0, 29.0 + (i / 4) as f32 * 20.0);
                    let start = (24.0, if second { 56.0 } else { 22.0 });
                    p.icon(mix(start.0, x, go), mix(start.1, y, go), 11.0, if second { 4 } else { 1 }, go.min(back))?;
                }
                Ok(())
            }
            GlancePress | GlanceHold | GlanceCorner => {
                let up = stay(t, if self == GlanceCorner { 1000.0 } else { 800.0 }, 2900.0, 200.0);
                p.glance(up)?;
                if self == GlanceCorner {
                    p.fill(0.0, 80.0, 160.0, 10.0, 0.0, Rgba::new(24, 26, 44, 235))?;
                    for i in 0..4 { p.icon(62.0 + i as f32 * 9.0, 82.2, 5.6, i, 1.0)?; }
                    p.fill(157.6, 80.0, 2.4, 10.0, 0.0, if up > 0.0 { ACCENT } else { faded(WHITE, 0.5) })?;
                    p.click(t, 900.0, (152.0, 79.0))?;
                    p.click(t, 2800.0, (152.0, 79.0))?;
                    return p.pointer(along(t, &[(0.0, 110.0, 60.0), (700.0, 151.0, 76.0)]));
                }
                let down = if self == GlanceHold { stay(t, 600.0, 2800.0, 90.0) } else { stay(t, 600.0, 950.0, 90.0) + stay(t, 2700.0, 3050.0, 90.0) };
                p.key(52.0, 72.0, 18.0, "", down)?;
                p.key(74.0, 72.0, 34.0, "", down)
            }
            EachSetup | ScaleToFit | KeepPlace => {
                let s = stay(t, 900.0, 3000.0, 400.0);
                let (w, h) = (mix(116.0, 70.0, s), mix(62.0, 44.0, s));
                let big = [(6.0, 6.0, 34.0, 26.0), (76.0, 6.0, 34.0, 38.0)];
                let small = match self {
                    ScaleToFit => big.map(|(x, y, pw, ph)| (x * 70.0 / 116.0, y * 44.0 / 62.0, pw * 70.0 / 116.0, ph * 44.0 / 62.0)),
                    KeepPlace => big,
                    _ => [(4.0, 4.0, 30.0, 21.0), (37.0, 4.0, 30.0, 34.0)],
                };
                let now = [0, 1].map(|i| (mix(big[i].0, small[i].0, s), mix(big[i].1, small[i].1, s), mix(big[i].2, small[i].2, s), mix(big[i].3, small[i].3, s)));
                p.screen(w, h, &now)
            }
            small => small.beside(p),
        }
    }

    /// The still pictures beside a row, 40 x 25 units.
    fn beside(self, p: &Pen) -> Result<()> {
        use Scene::*;
        let bar = |x, y, w, a: f32| p.fill(x, y, w, 1.9, 0.9, faded(WHITE, a));
        let pane = |x, y, w, h| { p.fill(x, y, w, h, 2.2, PANE)?; p.outline(x, y, w, h, 2.2, 0.6, EDGE) };
        let hand = |x, y| p.pointer_sized(x, y, 0.72);
        let ring = |x: f32, y: f32, r: f32| p.outline(x - r, y - r, r * 2.0, r * 2.0, r, 1.0, ACCENT);
        let tabs = |lit: usize| {
            pane(5.0, 5.0, 30.0, 16.0)?;
            for i in 0..3 {
                let x = 6.2 + i as f32 * 9.4;
                if i == lit { p.fill(x, 6.2, 8.8, 4.6, 1.2, Rgba::new(255, 255, 255, 80))?; }
                bar(x + 1.6, 7.6, 5.4, if i == lit { 1.0 } else { 0.5 })?;
            }
            Ok::<(), windows::core::Error>(())
        };
        match self {
            TitleClick => { pane(5.0, 8.0, 30.0, 7.0)?; bar(8.0, 10.6, 9.0, 1.0)?; ring(23.0, 11.5, 2.6)?; ring(23.0, 11.5, 4.6)?; hand(23.0, 11.5) }
            DockTop => { pane(7.0, -3.0, 26.0, 9.0)?; bar(10.0, 1.8, 10.0, 1.0)?; p.line((20.0, 19.0), (20.0, 11.0), 1.2, ACCENT)?; p.line((17.0, 13.6), (20.0, 10.6), 1.2, ACCENT)?; p.line((23.0, 13.6), (20.0, 10.6), 1.2, ACCENT) }
            ParentView => { p.folder(5.0, 7.0, 12.0, 1.0)?; p.line((19.0, 12.0), (22.0, 12.0), 1.0, WHITE)?; for i in 0..3 { p.icon(25.0, 5.0 + i as f32 * 5.6, 3.6, i, 1.0)?; bar(30.0, 5.9 + i as f32 * 5.6, 6.0, 0.8)?; } Ok(()) }
            DropOn => { pane(4.0, 5.0, 20.0, 15.0)?; bar(6.5, 7.4, 7.0, 1.0)?; p.outline(4.0, 5.0, 20.0, 15.0, 2.2, 0.9, ACCENT)?; pane(16.0, 9.0, 19.0, 13.0)?; bar(18.5, 11.4, 8.0, 1.0)?; hand(27.0, 12.4) }
            Ask => { pane(6.0, 5.0, 28.0, 15.0)?; bar(10.0, 8.6, 18.0, 0.9)?; p.fill(10.0, 13.6, 9.0, 3.6, 1.2, ACCENT)?; p.fill(21.0, 13.6, 9.0, 3.6, 1.2, Rgba::new(255, 255, 255, 80)) }
            TabHover => { tabs(1)?; hand(20.0, 9.0) }
            TabDelay => { tabs(0)?; hand(20.0, 9.0)?; p.wait(0.65, (31.0, 16.5), 3.0) }
            TabColor => { pane(5.0, 5.0, 30.0, 16.0)?; for i in 0..3 { p.fill(6.2 + i as f32 * 9.4, 6.2, 8.8, 4.6, 1.2, faded(ICONS[i], 0.9))?; } Ok(()) }
            Idle => { for i in 0..4 { p.icon(5.0 + (i % 2) as f32 * 8.0, 5.0 + (i / 2) as f32 * 8.0, 5.4, i, 0.3)?; } p.wait(0.7, (29.0, 12.5), 5.4)?; p.line((29.0, 12.5), (29.0, 9.6), 1.0, WHITE)?; p.line((29.0, 12.5), (31.2, 13.6), 1.0, WHITE) }
            ClickShows => { for i in 0..4 { p.icon(5.0 + (i % 2) as f32 * 8.0, 5.0 + (i / 2) as f32 * 8.0, 5.4, i, 1.0)?; } ring(28.0, 11.0, 3.4)?; hand(28.0, 11.0) }
            DropShows => { for i in 0..4 { p.icon(5.0 + (i % 2) as f32 * 8.0, 5.0 + (i / 2) as f32 * 8.0, 5.4, i, 1.0)?; } p.icon(24.0, 7.0, 6.0, 4, 0.9)?; hand(28.0, 11.0) }
            StartShows => { for i in 0..3 { p.icon(8.0 + i as f32 * 9.0, 6.0, 6.0, i, 1.0)?; } p.fill(0.0, 20.0, 40.0, 5.0, 0.0, Rgba::new(24, 26, 44, 235))?; for i in 0..4 { p.fill(17.4 + (i % 2) as f32 * 1.9, 20.7 + (i / 2) as f32 * 1.9, 1.5, 1.5, 0.0, ICONS[4])?; } Ok(()) }
            Bars => { pane(5.0, 4.0, 30.0, 17.0)?; p.fill(8.0, 6.6, 12.0, 2.2, 0.0, Rgba::new(150, 156, 184, 255))?; for i in 0..3 { p.fill(8.0 + i as f32 * 8.6, 11.6, 5.6, 5.6, 2.8, Rgba::new(150, 156, 184, 255))?; } Ok(()) }
            Keys | HoldKeys => { let d = if self == HoldKeys { 1.0 } else { 0.0 }; for (x, w) in [(6.0, 9.0), (17.0, 17.0)] { p.fill(x, 9.0, w, 9.0, 2.0, Rgba::new(120, 124, 150, 255))?; p.fill(x, 7.4 + d, w, 8.6, 2.0, if d > 0.0 { ACCENT } else { WHITE })?; } Ok(()) }
            EdgePull => { p.fill(36.0, 2.0, 2.0, 21.0, 1.0, ACCENT)?; p.line((31.0, 12.5), (13.0, 12.5), 1.2, WHITE)?; p.line((16.4, 9.2), (13.0, 12.5), 1.2, WHITE)?; p.line((16.4, 15.8), (13.0, 12.5), 1.2, WHITE)?; hand(30.0, 13.4) }
            Fingers => { for x in [22.0, 30.0] { p.fill(x - 3.2, 9.3, 6.4, 6.4, 3.2, Rgba::new(255, 255, 255, 110))?; p.outline(x - 3.2, 9.3, 6.4, 6.4, 3.2, 0.9, WHITE)?; } p.line((16.0, 12.5), (6.0, 12.5), 1.2, ACCENT)?; p.line((9.2, 9.4), (6.0, 12.5), 1.2, ACCENT)?; p.line((9.2, 15.6), (6.0, 12.5), 1.2, ACCENT) }
            AltKeys => { p.fill(5.0, 9.4, 12.0, 8.6, 2.0, ACCENT)?; for (x, d) in [(20.0, -1.0), (29.0, 1.0)] { p.fill(x, 9.4, 8.0, 8.6, 2.0, WHITE)?; let dark = Rgba::new(28, 30, 48, 255); p.line((x + 4.0 - d, 11.5), (x + 4.0 + d, 13.7), 1.0, dark)?; p.line((x + 4.0 + d, 13.7), (x + 4.0 - d, 15.9), 1.0, dark)?; } Ok(()) }
            MiddleDrag | BothDrag => { let both = self == BothDrag; p.mouse(23.0, 4.2, 0.96, both, !both, both)?; p.line((18.0, 12.5), (6.0, 12.5), 1.2, WHITE)?; p.line((9.2, 9.4), (6.0, 12.5), 1.2, WHITE)?; p.line((9.2, 15.6), (6.0, 12.5), 1.2, WHITE) }
            SlideShows => { for i in 0..3 { p.icon(6.0 + i as f32 * 9.0, 7.0, 6.0, i, [0.25, 0.6, 1.0][i])?; } for i in 0..2 { p.fill(16.0 + i as f32 * 5.0, 18.6, 2.6, 2.6, 1.3, faded(WHITE, [0.4, 1.0][i]))?; } Ok(()) }
            Tray => { p.fill(0.0, 15.0, 40.0, 10.0, 0.0, Rgba::new(24, 26, 44, 235))?; for i in 0..3 { p.fill(8.0 + i as f32 * 6.0, 18.2, 3.6, 3.6, 1.0, faded(WHITE, 0.45))?; } p.fill(27.0, 17.4, 5.4, 5.4, 1.4, ACCENT)?; p.outline(28.4, 18.8, 2.6, 2.6, 0.6, 0.7, Rgba::new(28, 30, 48, 255)) }
            Corner => { p.fill(0.0, 17.0, 40.0, 8.0, 0.0, Rgba::new(24, 26, 44, 235))?; p.fill(37.0, 17.0, 3.0, 8.0, 0.0, ACCENT)?; hand(33.0, 9.0) }
            KeepOpen => { p.window(3.0, 4.0, 22.0, 17.0, 0.9)?; pane(17.0, 7.0, 20.0, 14.0)?; bar(19.5, 9.4, 8.0, 1.0)?; p.icon(19.5, 13.4, 4.4, 0, 1.0)?; p.icon(25.5, 13.4, 4.4, 2, 1.0) }
            Snap => { pane(4.0, 5.0, 15.0, 15.0)?; pane(20.0, 5.0, 16.0, 15.0)?; p.fill(18.9, 3.0, 1.2, 19.0, 0.6, ACCENT)?; bar(6.5, 7.6, 6.0, 1.0)?; bar(22.5, 7.6, 7.0, 1.0) }
            Gap => { pane(3.0, 5.0, 14.0, 15.0)?; pane(23.0, 5.0, 14.0, 15.0)?; p.fill(17.0, 5.0, 6.0, 15.0, 0.0, faded(ACCENT, 0.5))?; bar(5.5, 7.6, 6.0, 1.0)?; bar(25.5, 7.6, 6.0, 1.0) }
            Cells => { pane(5.0, 4.0, 30.0, 17.0)?; for i in 0..6 { p.outline(6.6 + (i % 3) as f32 * 9.2, 5.6 + (i / 3) as f32 * 7.2, 8.4, 6.4, 1.0, 0.6, faded(WHITE, 0.35))?; p.icon(8.9 + (i % 3) as f32 * 9.2, 6.9 + (i / 3) as f32 * 7.2, 3.8, i, 1.0)?; } Ok(()) }
            Align => { pane(4.0, 6.0, 13.0, 14.0)?; pane(23.0, 6.0, 13.0, 9.0)?; p.fill(1.0, 5.4, 38.0, 1.2, 0.0, ACCENT)?; bar(6.5, 9.0, 6.0, 1.0)?; bar(25.5, 9.0, 6.0, 1.0) }
            Spacing => { for i in 0..6 { p.icon(6.0 + (i % 3) as f32 * 11.4, 4.6 + (i / 3) as f32 * 9.6, 5.4, i, 1.0)?; } for x in [12.7, 24.1] { p.line((x, 7.3), (x + 3.4, 7.3), 0.8, faded(WHITE, 0.7))?; } Ok(()) }
            _ => Ok(()),
        }
    }
}

// ---- which picture plays -------------------------------------------------------------------------

type Shown = (Scene, RectF, Rgba);
/// A picture to paint again: the moment, and where.
pub type Again = (Shown, f32);

/// Between two pictures, and after the last frame of one.
const PAUSE: f32 = 500.0;

/// The pictures of the page as last painted, and the one that moves.
#[derive(Default)]
pub struct Stage {
    /// In reading order, in client pixels, with the color under them.
    shown: Vec<Shown>,
    playing: Option<(Scene, f64)>,
}

thread_local! {
    static STAGE: std::cell::RefCell<Stage> = std::cell::RefCell::new(Stage::default());
}

/// A page is about to be painted: forget the pictures of the last one.
pub fn begin() { STAGE.with(|s| s.borrow_mut().shown.clear()) }

/// Paint `scene` as it is right now, and remember where it is and the color `under` it.
pub fn show(ctx: &Ctx, rect: RectF, scene: Scene, under: Rgba) -> Result<()> {
    let at = STAGE.with(|s| {
        let mut s = s.borrow_mut();
        s.shown.push((scene, rect, under));
        s.playing.filter(|(p, _)| *p == scene).map(|(_, since)| (crate::motion::now_ms() - since) as f32)
    });
    scene.draw(ctx, rect, moment(scene, at))
}

/// The moment to draw: `at` while it plays, else its rest.
fn moment(scene: Scene, at: Option<f32>) -> f32 { at.filter(|t| (0.0..scene.length()).contains(t)).unwrap_or(scene.rest()) }

impl Stage {
    /// The next frame at `now`: the pictures to paint again and their moments. `view` is the part of the window
    /// that shows the page; `pointer` the pointer in it.
    fn frame(&mut self, now: f64, view: RectF, pointer: Option<(f32, f32)>) -> Vec<Again> {
        let inside = |r: &RectF| r.top >= view.top && r.bottom <= view.bottom;
        let ready: Vec<_> = self.shown.iter().filter(|(_, r, _)| inside(r)).copied().collect();
        let mut again = Vec::new();
        let mut settle = |playing: Option<(Scene, f64)>| if let Some((old, _)) = playing {
            if let Some(at) = self.shown.iter().find(|s| s.0 == old) { again.push((*at, old.rest())) }
        };
        let under = pointer.and_then(|(x, y)| ready.iter().find(|(_, r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)).map(|s| s.0);
        let over = |(s, since): (Scene, f64)| (now - since) as f32 >= s.length() + PAUSE;
        let place = |s: Scene| ready.iter().position(|r| r.0 == s);
        let next = match self.playing {
            _ if ready.is_empty() => None,
            Some((s, since)) if under.is_none_or(|u| u == s) && place(s).is_some() && !over((s, since)) => Some((s, since)),
            // the one under the pointer goes round and round
            Some((s, _)) if under.is_none() => Some((ready[place(s).map_or(0, |i| (i + 1) % ready.len())].0, now)),
            _ => Some((under.unwrap_or(ready[0].0), now)),
        };
        if self.playing.map(|p| p.0) != next.map(|p| p.0) { settle(self.playing); }
        self.playing = next;
        if let Some((s, since)) = next {
            if let Some(at) = ready.iter().find(|r| r.0 == s) { again.push((*at, moment(s, Some((now - since) as f32)))) }
        }
        again
    }
}

/// Whether the page shows a picture that can move.
pub fn any() -> bool { STAGE.with(|s| !s.borrow().shown.is_empty()) }

/// Paint the pictures of a frame over the ones there.
pub fn paint(surface: &mut crate::render::Surface, frame: &[Again]) -> Result<()> {
    if frame.is_empty() { return Ok(()) }
    surface.draw(|ctx| frame.iter().try_for_each(|&((scene, rect, under), at)| {
        ctx.fill_rect(rect, under)?;
        scene.draw(ctx, rect, at)
    }))
}

/// See [`Stage::frame`].
pub fn frame(view: RectF, pointer: Option<(f32, f32)>) -> Vec<Again> {
    STAGE.with(|s| s.borrow_mut().frame(crate::motion::now_ms(), view, pointer))
}

/// Everything stands still again; the pictures to paint once more.
pub fn stop() -> Vec<Again> {
    STAGE.with(|s| {
        let mut s = s.borrow_mut();
        let old = s.playing.take();
        old.and_then(|(p, _)| s.shown.iter().find(|s| s.0 == p).copied()).map(|at| (at, at.0.rest())).into_iter().collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOVING: [Scene; 28] = {
        use Scene::*;
        [Draw, Rename, Move, FoldHover, FoldPause, FoldClick, HideAll, HideLoose, HideCorrals, TabDrop, TabOut, TabSwap, RangePull, RangeCarry, RangeApp,
            SlideOff, Slide, Bounce, GateMake, GateOpen, GateSize, GateGather, GlancePress, GlanceHold, GlanceCorner, EachSetup, ScaleToFit, KeepPlace]
    };
    const SMALL: [Scene; 28] = {
        use Scene::*;
        [TitleClick, DockTop, ParentView, DropOn, Ask, TabHover, TabDelay, TabColor, Idle, ClickShows, DropShows, StartShows, Bars, Keys,
            EdgePull, Fingers, AltKeys, MiddleDrag, BothDrag, SlideShows, Tray, Corner, KeepOpen, HoldKeys, Snap, Gap, Cells, Align]
    };

    fn picture(scene: Scene, w: u32, at: f32) -> crate::render::Surface {
        let h = scene.height(w as f32) as u32;
        let mut s = crate::render::Surface::new(w, h).unwrap();
        s.draw(|ctx| { ctx.clear(Rgba::new(28, 28, 32, 255)); scene.draw(ctx, RectF::new(0.0, 0.0, w as f32, h as f32), at) }).unwrap();
        s
    }

    #[test]
    fn every_picture_moves_and_rests_inside_its_round() {
        for scene in MOVING {
            assert!(!scene.small() && scene.length() > 2000.0 && scene.rest() < scene.length(), "{scene:?}");
            let shots: Vec<_> = (0..8).map(|i| picture(scene, 160, scene.length() * i as f32 / 8.0).pixels().to_vec()).collect();
            assert!(shots.iter().any(|s| s != &shots[0]), "{scene:?} never moves");
        }
        for scene in SMALL { assert!(scene.small(), "{scene:?}"); }
        assert!(Scene::Spacing.small());
    }

    #[test]
    fn one_plays_at_a_time_in_turn_and_the_pointer_chooses() {
        let at = |i: f32| RectF::new(i * 100.0, 0.0, i * 100.0 + 90.0, 50.0);
        let view = RectF::new(0.0, 0.0, 400.0, 100.0);
        let shown = [Scene::Draw, Scene::Rename, Scene::Move].into_iter().enumerate().map(|(i, s)| (s, at(i as f32), PANE)).collect();
        let mut stage = Stage { shown, playing: None };
        assert_eq!(stage.frame(0.0, view, None).iter().map(|f| f.0.0).collect::<Vec<_>>(), [Scene::Draw]);
        let mid = stage.frame(1000.0, view, None);
        assert_eq!((mid.len(), mid[0].1), (1, 1000.0));
        // its round is over: it rests for a moment, then the next one starts
        assert_eq!(stage.frame(4000.0, view, None)[0].1, Scene::Draw.rest());
        let turn = stage.frame(4500.0, view, None);
        assert_eq!(turn.iter().map(|f| (f.0.0, f.1)).collect::<Vec<_>>(), [(Scene::Draw, Scene::Draw.rest()), (Scene::Rename, 0.0)]);
        let chosen = stage.frame(4600.0, view, Some((210.0, 10.0)));
        assert_eq!(chosen.iter().map(|f| f.0.0).collect::<Vec<_>>(), [Scene::Rename, Scene::Move]);
        let again = stage.frame(4600.0 + 4700.0, view, Some((210.0, 10.0)));
        assert_eq!(again.iter().map(|f| (f.0.0, f.1)).collect::<Vec<_>>(), [(Scene::Move, 0.0)], "round and round under the pointer");
        // scrolled away
        assert_eq!(stage.frame(9400.0, RectF::new(0.0, 60.0, 400.0, 100.0), None).len(), 1);
        assert!(stage.playing.is_none());
    }

    /// `target/qa/scenes/*.png`: every picture at eight moments, and the small ones.
    #[test]
    #[ignore]
    fn contact_sheet() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/qa/scenes");
        std::fs::create_dir_all(&dir).unwrap();
        for (page, scenes) in MOVING.chunks(9).enumerate() {
            let (w, h) = (176.0f32, 99.0f32);
            let mut s = crate::render::Surface::new(9 * 184, scenes.len() as u32 * 107).unwrap();
            s.draw(|ctx| {
                ctx.clear(Rgba::new(28, 28, 32, 255));
                for (row, scene) in scenes.iter().enumerate() {
                    for col in 0..9 {
                        let at = if col == 0 { scene.rest() } else { scene.length() * (col as f32 - 0.5) / 8.0 };
                        let (x, y) = (col as f32 * 184.0 + 4.0, row as f32 * 107.0 + 4.0);
                        scene.draw(ctx, RectF::new(x, y, x + w, y + h), at)?;
                    }
                }
                Ok(())
            }).unwrap();
            s.save_png(&dir.join(format!("moving{page}.png"))).unwrap();
        }
        let mut s = crate::render::Surface::new(8 * 140, 4 * 90).unwrap();
        s.draw(|ctx| {
            ctx.clear(Rgba::new(28, 28, 32, 255));
            for (i, scene) in SMALL.iter().chain([&Scene::Spacing]).enumerate() {
                let (x, y) = ((i % 8) as f32 * 140.0 + 6.0, (i / 8) as f32 * 90.0 + 6.0);
                scene.draw(ctx, RectF::new(x, y, x + 80.0, y + 50.0), 0.0)?;
                scene.draw(ctx, RectF::new(x + 88.0, y, x + 128.0, y + 25.0), 0.0)?;
            }
            Ok(())
        }).unwrap();
        s.save_png(&dir.join("small.png")).unwrap();
    }
}
