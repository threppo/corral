//! Suggested Corrals (docs/design/gather-suggest-spec.md section 2): when many loose icons of one kind lie on the desktop, a
//! small card beside them offers to group them. Part of the desktop surface; nothing changes before a click, and then only
//! the arrangement, never a file.

use super::range_menu::free_spot;
use super::{App, Drag, log, selection};
use crate::geometry::{Rect, to_dip, to_px};
use crate::gate_filter::FilterKind;
use crate::model::GroupContent;
use crate::render::{Align, Ctx, RectF, Rgba, TextStyle, measure_text};
use crate::settings_ui::kit::theme::{Theme, font_family};
use crate::shell::ShellItem;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use windows::Win32::Foundation::{LRESULT, POINT};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Fewer icons than this are no pile.
const ENOUGH: usize = 6;
const WM_MOUSELEAVE: u32 = 0x02a3;

/// What can be suggested, in this order. Programs, shortcuts and folders are not: people keep those loose on purpose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind { Screenshots, Pictures, Documents, Media, Archives }

const KINDS: [Kind; 5] = [Kind::Screenshots, Kind::Pictures, Kind::Documents, Kind::Media, Kind::Archives];

impl Kind {
    /// Its name in the layout file.
    fn key(self) -> &'static str {
        match self {
            Kind::Screenshots => "screenshots",
            Kind::Pictures => "pictures",
            Kind::Documents => "documents",
            Kind::Media => "media",
            Kind::Archives => "archives",
        }
    }
    fn title(self) -> &'static str {
        crate::lang::tr(match self {
            Kind::Screenshots => "Screenshots",
            Kind::Pictures => "Pictures",
            Kind::Documents => "Documents",
            Kind::Media => "Audio & video",
            Kind::Archives => "Archives",
        })
    }
}

/// Names Windows and common tools give to pictures of the screen, in the languages Corral speaks.
fn is_screenshot(name: &str) -> bool {
    let name = name.rsplit('\\').next().unwrap_or(name).to_lowercase();
    ["screenshot", "screen shot", "zrzut ekranu", "snipaste", "snip_"].iter().any(|s| name.starts_with(s))
}

fn kind_of(item: &ShellItem) -> Option<Kind> {
    let has = |k: FilterKind| k.matches(item);
    if has(FilterKind::Images) { return Some(if is_screenshot(&item.parsing_name) { Kind::Screenshots } else { Kind::Pictures }); }
    [(FilterKind::Documents, Kind::Documents), (FilterKind::Media, Kind::Media), (FilterKind::Archives, Kind::Archives)]
        .into_iter().find(|(filter, _)| has(*filter)).map(|(_, kind)| kind)
}

/// The pile to offer, as places in `kinds`. A few screenshots among other pictures count as pictures. A kind turned down
/// stays quiet until there are twice as many.
fn pile(kinds: &[Option<Kind>], quiet: impl Fn(Kind) -> usize) -> Option<(Kind, Vec<usize>)> {
    let few_shots = kinds.iter().filter(|k| **k == Some(Kind::Screenshots)).count() < ENOUGH;
    KINDS.into_iter().find_map(|kind| {
        let of: Vec<usize> = kinds.iter().enumerate()
            .filter(|(_, k)| **k == Some(kind) || (few_shots && kind == Kind::Pictures && **k == Some(Kind::Screenshots)))
            .map(|(n, _)| n).collect();
        (of.len() >= ENOUGH.max(2 * quiet(kind))).then_some((kind, of))
    })
}

/// `me`, or the nearest place in `work` that touches nothing.
fn place(me: Rect, work: Rect, others: &[Rect], gap: i32) -> Option<Rect> {
    let me = me.offset((work.right - me.right).min(0), (work.bottom - me.bottom).min(0));
    let me = me.offset((work.left - me.left).max(0), (work.top - me.top).max(0));
    let clear = |r: Rect| !others.iter().any(|o| r.left < o.right && o.left < r.right && r.top < o.bottom && o.top < r.bottom);
    if clear(me) { return Some(me); }
    free_spot(me, work, others, gap, 0).map(|(dx, dy)| me.offset(dx, dy))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part { Card, Group, Quiet }

/// The card on screen. Rectangles are desktop surface pixels.
struct Card {
    kind: Kind,
    names: Vec<String>,
    /// The Corral that already holds mostly this kind.
    into: Option<u64>,
    monitor: usize,
    rect: Rect,
    group: Rect,
    quiet: Rect,
    label: String,
}

impl Card {
    fn part_at(&self, p: (i32, i32)) -> Option<Part> {
        if self.group.contains(p.0, p.1) { Some(Part::Group) }
        else if self.quiet.contains(p.0, p.1) { Some(Part::Quiet) }
        else { self.rect.contains(p.0, p.1).then_some(Part::Card) }
    }
}

#[derive(Default)]
pub(super) struct Suggest {
    /// Everything the card depends on, so it is worked out again only when something changed.
    stamp: u64,
    card: Option<Card>,
    hover: Option<Part>,
    pressed: Option<Part>,
}

impl App {
    /// Work out which card to show, if any. Called before each painting of the desktop surface; cheap when nothing changed.
    pub(super) fn refresh_suggestion(&mut self) {
        if !matches!(self.drag, Drag::None) || self.ole_drag.is_some() || self.pages.moving() { return; }
        let quiet_time = !self.settings.suggest_corrals || self.settings.disabled || self.layout.desktop_locked
            || self.layout_recovery.first_run.waiting() || self.settings.round_up.has_work() || self.quick_hide.loose_alpha() != 255;
        let loose: Vec<usize> = if quiet_time { Vec::new() } else {
            (0..self.items.len()).filter(|&i| {
                let item = &self.items[i];
                let name = &item.shell.parsing_name;
                item.gate.is_none() && item.placed && self.group_of(name).is_none() && self.page_name_visible(name)
                    && !self.pending_drops.contains_key(&name.to_lowercase())
            }).collect()
        };
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        for &i in &loose { (&self.items[i].shell.parsing_name, self.items[i].pos).hash(&mut hash); }
        let corrals: Vec<Rect> = if loose.len() < ENOUGH { Vec::new() } else {
            self.layout.groups.iter()
                .filter(|g| self.page_group_visible(g) && crate::tabs::body_visible(&self.layout.groups, g))
                .map(|g| self.open_rect(g)).collect()
        };
        for r in corrals.iter().chain(self.monitors.iter().map(|m| &m.work)) { (r.left, r.top, r.right, r.bottom).hash(&mut hash); }
        for g in &self.layout.groups { if let GroupContent::Items { items } = &g.content { (g.id, &g.title, items.len()).hash(&mut hash); } }
        self.layout.quiet_suggestions.hash(&mut hash);
        (self.loose_cell(), self.pages.current, Kind::Pictures.title()).hash(&mut hash);
        let stamp = hash.finish();
        if self.suggest.stamp == stamp { return; }
        let card = self.suggestion(&loose, &corrals);
        self.suggest = Suggest { stamp, card, ..Default::default() };
    }

    fn suggestion(&self, loose: &[usize], corrals: &[Rect]) -> Option<Card> {
        let kinds: Vec<Option<Kind>> = loose.iter().map(|&i| kind_of(&self.items[i].shell)).collect();
        let (kind, of) = pile(&kinds, |k| self.layout.quiet_suggestions.get(k.key()).map_or(0, |n| *n as usize))?;
        let cells: Vec<Rect> = loose.iter().map(|&i| self.loose_cell_rect(&self.items[i])).collect();
        let (ox, oy) = self.origin();
        // the monitor most of them lie on
        let on = |m: usize| of.iter().filter(|&&n| {
            let c = cells[n];
            self.monitors[m].bounds.offset(-ox, -oy).contains((c.left + c.right) / 2, (c.top + c.bottom) / 2)
        }).count();
        let monitor = (0..self.monitors.len()).rev().max_by_key(|&m| on(m)).filter(|&m| on(m) > 0)?;
        let (work, dpi) = (self.monitors[monitor].work.offset(-ox, -oy), self.monitors[monitor].dpi);
        let into = self.corral_of_kind(kind);
        let label = match &into { Some((_, title)) => crate::trf!("Add to {}", title), None => crate::lang::tr("Group them").to_string() };
        let px = |v: i32| to_px(v, dpi);
        let wide = |text: &str, weight| measure_text(text, font_family(), px(13) as f32, weight).map_or(0, |m| m.0.ceil() as i32);
        let (button, quiet) = (wide(&label, 600) + px(28), wide(crate::lang::tr("Not now"), 400) + px(28));
        let head = wide(kind.title(), 600) * 14 / 13 + px(8 + 24 + 16 + 3 * 30);
        let size = (px(28) + head.max(button + px(8) + quiet), px(96));
        // beside the pile, in the middle of its height
        let mine = || of.iter().map(|&n| cells[n]).filter(|c| work.contains(c.left, c.top));
        let (right, top, bottom) = (mine().map(|c| c.right).max()?, mine().map(|c| c.top).min()?, mine().map(|c| c.bottom).max()?);
        let y = (top + bottom - size.1) / 2;
        let start = Rect::new(right + px(12), y, right + px(12) + size.0, y + size.1);
        let others: Vec<Rect> = corrals.iter().chain(&cells).copied().collect();
        let rect = place(start, work, &others, px(12))?;
        let by = rect.bottom - px(14 + 32);
        let group = Rect::new(rect.left + px(14), by, rect.left + px(14) + button, by + px(32));
        log(&format!("suggestion: {} {} at {},{}", of.len(), kind.key(), rect.left, rect.top));
        Some(Card {
            kind, monitor, rect, group, label, into: into.map(|(id, _)| id),
            names: of.iter().map(|&n| self.items[loose[n]].shell.parsing_name.clone()).collect(),
            quiet: Rect::new(group.right + px(8), by, group.right + px(8) + quiet, by + px(32)),
        })
    }

    /// The Corral on this Range that holds mostly icons of `kind`.
    fn corral_of_kind(&self, kind: Kind) -> Option<(u64, String)> {
        let known: HashMap<String, Kind> = self.items.iter().filter(|i| i.gate.is_none())
            .filter_map(|i| Some((i.shell.parsing_name.to_lowercase(), kind_of(&i.shell)?))).collect();
        self.layout.groups.iter().filter(|g| self.page_group_visible(g) && !g.title.trim().is_empty()).find_map(|g| {
            let GroupContent::Items { items } = &g.content else { return None };
            let same = items.iter().filter(|n| known.get(&n.to_lowercase()) == Some(&kind)).count();
            (same >= 3 && same * 2 > items.len()).then(|| (g.id, g.title.clone()))
        })
    }

    /// The pointer is on the card and it means this icon: it shows as if selected.
    pub(super) fn suggestion_means(&self, name: &str) -> bool {
        self.suggest.hover.is_some() && self.suggest.card.as_ref().is_some_and(|c| c.names.iter().any(|n| n == name))
    }

    pub(super) fn draw_suggestion(&self, ctx: &Ctx) -> windows::core::Result<()> {
        let Some(card) = &self.suggest.card else { return Ok(()) };
        if self.pages.snapshotting { return Ok(()); }
        let dpi = self.monitors.get(card.monitor).map_or(96, |m| m.dpi);
        let d = |v: f32| v * dpi as f32 / 96.0;
        let f = |r: Rect| RectF::new(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
        let theme = Theme::new(crate::menu_theme::system_uses_light_theme());
        let mut thumbs = Vec::new();
        for item in self.items.iter().filter(|i| i.gate.is_none() && card.names.contains(&i.shell.parsing_name)) {
            thumbs.extend(item.icon.as_ref());
            if thumbs.len() == 3 { break; }
        }
        let r = f(card.rect);
        for (grow, a) in [(4.0, 12), (2.5, 18), (1.0, 26)] {
            ctx.fill_rounded_rect(RectF::new(r.left - d(grow), r.top - d(grow) + d(2.0), r.right + d(grow), r.bottom + d(grow) + d(2.0)), d(12.0 + grow), Rgba::new(0, 0, 0, a))?;
        }
        ctx.framed_rounded_rect(r, d(12.0), d(1.0), theme.surface, theme.border)?;
        let mut text = TextStyle { family: font_family(), size_px: d(14.0), weight: 600, color: theme.text, align: Align::Left, shadow: None };
        let row = RectF::new(r.left + d(14.0), r.top + d(12.0), r.right - d(14.0), r.top + d(38.0));
        ctx.draw_text(card.kind.title(), row, &text)?;
        let title_w = measure_text(card.kind.title(), text.family, text.size_px, 600)?.0;
        text = TextStyle { size_px: d(13.0), weight: 400, color: theme.secondary, ..text };
        ctx.draw_text(&card.names.len().to_string(), RectF::new(row.left + title_w + d(8.0), row.top, row.right, row.bottom), &text)?;
        for (n, icon) in thumbs.iter().rev().enumerate() {
            let left = row.right - d(26.0) - n as f32 * d(30.0);
            ctx.draw_bitmap(&icon.bgra_premultiplied, icon.width, icon.height, RectF::new(left, row.top, left + d(26.0), row.top + d(26.0)), 1.0)?;
        }
        let hot = |p| self.suggest.hover == Some(p);
        ctx.fill_rounded_rect(f(card.group), d(6.0), if hot(Part::Group) { theme.accent_hover } else { theme.accent })?;
        ctx.framed_rounded_rect(f(card.quiet), d(6.0), d(1.0), if hot(Part::Quiet) { theme.control_hover } else { theme.control }, theme.border)?;
        text = TextStyle { align: Align::Center, weight: 600, color: theme.on_accent, ..text };
        ctx.draw_text(&card.label, f(card.group), &text)?;
        text = TextStyle { weight: 400, color: theme.text, ..text };
        ctx.draw_text(crate::lang::tr("Not now"), f(card.quiet), &text)
    }

    /// The mouse on the card. `None`: it is not on it, the desktop goes on as usual.
    pub(super) fn suggestion_input(&mut self, msg: u32, point: (i32, i32)) -> Option<LRESULT> {
        if !matches!(self.drag, Drag::None) || self.draw_active() || self.pages.moving() { return None; }
        let card = self.suggest.card.as_ref()?;
        if msg == WM_SETCURSOR {
            let mut cursor = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut cursor);
                let _ = ScreenToClient(self.surface_hwnd, &mut cursor);
            }
            let shape = match card.part_at((cursor.x, cursor.y))? { Part::Card => IDC_ARROW, _ => IDC_HAND };
            unsafe { SetCursor(LoadCursorW(None, shape).unwrap_or_default()); }
            return Some(LRESULT(1));
        }
        if !matches!(msg, WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_RBUTTONDBLCLK) { return None; }
        let part = if msg == WM_MOUSELEAVE { None } else { card.part_at(point) };
        if part != self.suggest.hover {
            self.suggest.hover = part;
            self.render_surface();
        }
        if msg == WM_MOUSELEAVE { return None; }
        let part = part?;
        match msg {
            WM_MOUSEMOVE => {
                use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
                let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.surface_hwnd, dwHoverTime: 0 };
                unsafe { let _ = TrackMouseEvent(&mut track); }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => self.suggest.pressed = Some(part),
            WM_LBUTTONUP if self.suggest.pressed.take() == Some(part) => match part {
                Part::Group => self.take_suggestion(),
                Part::Quiet => self.decline_suggestion(),
                Part::Card => {}
            },
            _ => {}
        }
        Some(LRESULT(0))
    }

    fn decline_suggestion(&mut self) {
        let Some(card) = self.suggest.card.take() else { return };
        log(&format!("suggestion: {} not now", card.kind.key()));
        self.layout.quiet_suggestions.insert(card.kind.key().into(), card.names.len() as u32);
        self.save();
        self.render_surface();
    }

    fn take_suggestion(&mut self) {
        let Some(card) = self.suggest.card.take() else { return };
        let names: Vec<String> = card.names.iter().filter(|n| self.group_of(n).is_none()).cloned().collect();
        let Some(monitor) = self.monitors.get(card.monitor).cloned() else { return };
        let target = card.into.filter(|id| self.layout.groups.iter().any(|g| g.id == *id));
        let id = match target {
            Some(id) => { self.push_undo_before("Group icons"); id }
            None => {
                let dpi = monitor.dpi;
                let cell = crate::icon_metrics::cell_metrics(&self.cell_inputs(dpi, crate::icon_metrics::ZOOM_DEFAULT, self.settings.group_spacing_matches_desktop));
                let n = names.len() as i32;
                let cols = if n <= 9 { 3 } else { 4 };
                let (w, h) = cell.body_size_for(cols, ((n + cols - 1) / cols).min(4));
                let strip = self.title_strip_px(dpi);
                let (ox, oy) = self.origin();
                let work = monitor.work.offset(-ox, -oy);
                let corrals: Vec<Rect> = self.layout.groups.iter()
                    .filter(|g| self.page_group_visible(g) && crate::tabs::body_visible(&self.layout.groups, g)).map(|g| self.open_rect(g)).collect();
                // the icons that stay loose keep their places, when there is room beside them
                let mut all = corrals.clone();
                all.extend(self.items.iter().filter(|i| i.gate.is_none() && i.placed && self.group_of(&i.shell.parsing_name).is_none()
                    && !names.contains(&i.shell.parsing_name) && self.page_name_visible(&i.shell.parsing_name)).map(|i| self.loose_cell_rect(i)));
                let me = Rect::new(card.rect.left, card.rect.top, card.rect.left + w, card.rect.top + strip + h);
                let gap = to_px(12, dpi);
                let outer = place(me, work, &all, gap).or_else(|| place(me, work, &corrals, gap)).unwrap_or(me).offset(ox, oy);
                let body = Rect::new(outer.left, outer.top + strip, outer.right, outer.bottom);
                self.add_created_group(card.kind.title().to_string(), monitor.name.clone(), crate::creation::body_to_dip(body, monitor.work, dpi),
                    GroupContent::Items { items: Vec::new() }, Some((to_dip(w, dpi).max(1), to_dip(h, dpi).max(1))))
            }
        };
        let end = self.layout.groups.iter().find(|g| g.id == id).map_or(0, |g| match &g.content { GroupContent::Items { items } => items.len(), _ => 0 });
        selection::insert_set(&mut self.layout, &names, id, end);
        self.layout.quiet_suggestions.remove(card.kind.key());
        log(&format!("suggestion: {} {} into Corral {id}", names.len(), card.kind.key()));
        self.record_desk_edit();
        self.save();
        self.refresh_all();
        // the next key belongs to the desktop, Ctrl+Z for one
        self.peek_set_focus(self.surface_hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(name: &str) -> Option<Kind> {
        kind_of(&ShellItem { parsing_name: format!(r"C:\Users\me\Desktop\{name}"), display_name: name.into(), is_folder: false, is_link: false, attributes: 0, modified_unix: None, size: None })
    }

    #[test]
    fn kinds_come_from_the_name_and_leave_out_what_people_keep_loose() {
        assert_eq!(of("Screenshot 2026-12-25.png"), Some(Kind::Screenshots));
        assert_eq!(of("Zrzut ekranu (3).png"), Some(Kind::Screenshots));
        assert_eq!(of("Screenshot tips.txt"), Some(Kind::Documents));
        assert_eq!(of("beach.JPG"), Some(Kind::Pictures));
        assert_eq!(of("song.mp3"), Some(Kind::Media));
        assert_eq!(of("old.zip"), Some(Kind::Archives));
        assert_eq!((of("Editor.lnk"), of("setup.exe"), of("thing")), (None, None, None));
    }

    #[test]
    fn a_pile_needs_six_and_stays_quiet_until_it_doubles() {
        let shots = |n| vec![Some(Kind::Screenshots); n];
        assert!(pile(&shots(5), |_| 0).is_none());
        assert_eq!(pile(&shots(6), |_| 0).unwrap().0, Kind::Screenshots);
        assert!(pile(&shots(11), |_| 6).is_none());
        assert_eq!(pile(&shots(12), |_| 6).unwrap().1.len(), 12);
        // too few screenshots for a pile of their own are pictures
        let mut mixed = shots(4);
        mixed.extend([Some(Kind::Pictures), None, Some(Kind::Pictures)]);
        assert_eq!(pile(&mixed, |_| 0), Some((Kind::Pictures, vec![0, 1, 2, 3, 4, 6])));
        // screenshots turned down are not offered again as pictures
        let mut turned_down = shots(7);
        turned_down.extend([Some(Kind::Pictures); 3]);
        assert!(pile(&turned_down, |k| if k == Kind::Screenshots { 7 } else { 0 }).is_none());
    }

    #[test]
    fn the_card_stays_on_the_monitor_and_off_everything_else() {
        let work = Rect::new(0, 0, 1000, 800);
        assert_eq!(place(Rect::new(900, -20, 1100, 80), work, &[], 10), Some(Rect::new(800, 0, 1000, 100)));
        let wall = Rect::new(100, 0, 1000, 700);
        let spot = place(Rect::new(300, 300, 500, 400), work, &[wall], 0).unwrap();
        assert_eq!(spot, Rect::new(300, 700, 500, 800));
        assert_eq!(place(Rect::new(300, 300, 500, 400), work, &[Rect::new(0, 0, 1000, 750)], 10), None);
    }
}
