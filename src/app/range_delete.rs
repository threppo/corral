//! Deleting a Range (named-ranges-spec 10): what is on it moves to the Range before it, or to the next one when it
//! was the first. Only numbers and places change; no file is touched.

use super::covered_icons::cell_covered;
use super::item_drag::drop_grid;
use super::{App, log};
use crate::geometry::Rect;
use crate::{pages, tabs};

impl App {
    /// The caller checked that Range `number` exists and that the desktop is idle.
    pub(super) fn delete_range(&mut self, number: i32) -> Result<(), String> {
        let count = self.pages_count();
        if count < 2 { return Err(crate::lang::tr("This is your only Range.").into()); }
        self.finish_note_edit(true);
        self.push_undo_before(crate::lang::tr("Delete Range"));
        let target = pages::after_delete(number, number);
        let moved: Vec<u64> = self.layout.groups.iter()
            .filter(|g| !g.all_pages && g.swipe_index == number && tabs::body_visible(&self.layout.groups, g)).map(|g| g.id).collect();
        // loose icons: index, was on the deleted Range, was under a Corral
        let icons: Vec<(usize, bool, bool)> = self.items.iter().enumerate()
            .filter(|(_, i)| i.gate.is_none() && i.placed && self.group_of(&i.shell.parsing_name).is_none())
            .map(|(at, i)| {
                let page = self.layout.icon_page(&i.shell.parsing_name);
                (at, page == number, cell_covered(self.loose_cell_rect(i), &self.corral_rects(page)))
            }).collect();

        for g in &mut self.layout.groups { g.swipe_index = pages::after_delete(g.swipe_index, number); }
        for page in self.layout.icon_pages.values_mut() { *page = pages::after_delete(*page, number); }
        self.layout.icon_pages.retain(|_, page| *page != 0); // the default is not stored
        crate::range_names::renumber(&mut self.layout.ranges, &[number]);
        self.pages.apps.forget();
        self.pages.apps.renumber(&[number]);
        self.pages.current = pages::after_delete(self.pages.current, number);
        self.pages.count = count - 1;
        self.pages.replaced += 1;

        for id in &moved { self.make_room_on_range(*id, target); }
        let icons_moved = self.clear_icons_on_range(target, &icons);
        log(&format!("ranges: deleted {number}, {} Corral(s) to {target}, {icons_moved} icon(s) to a free place", moved.len()));
        self.sync_range_keys();
        self.record_desk_edit();
        self.save();
        self.page_refresh();
        self.dots_show(self.pages.current);
        Ok(())
    }

    /// What the Corrals of a Range cover now, folded or not.
    fn corral_rects(&self, range: i32) -> Vec<Rect> {
        self.layout.groups.iter()
            .filter(|g| pages::group_visible(true, g.swipe_index, g.all_pages, range) && tabs::body_visible(&self.layout.groups, g))
            .map(|g| self.group_client_rect(g)).collect()
    }

    /// Icons that came to `range` on top of an icon there, and icons a Corral covers only since the move, go to
    /// the nearest free place. `icons`: index, came with the move, was covered before.
    fn clear_icons_on_range(&mut self, range: i32, icons: &[(usize, bool, bool)]) -> usize {
        let corrals = self.corral_rects(range);
        let here: Vec<(usize, bool, bool, Rect)> = icons.iter()
            .filter(|(at, ..)| self.layout.icon_page(&self.items[*at].shell.parsing_name) == range)
            .map(|&(at, came, was)| (at, came, was, self.loose_cell_rect(&self.items[at]))).collect();
        let own: Vec<Rect> = here.iter().filter(|(_, came, ..)| !came).map(|(.., cell)| *cell).collect();
        let (going, staying): (Vec<_>, Vec<_>) = here.into_iter()
            .partition(|&(_, came, was, cell)| came && cell_covered(cell, &own) || !was && cell_covered(cell, &corrals));
        let edges = |r: &Rect| (r.left, r.top, r.right, r.bottom);
        let mut blocked: Vec<_> = corrals.iter().chain(staying.iter().map(|(.., cell)| cell)).map(edges).collect();
        let (ox, oy) = self.origin();
        let footprint = self.loose_cell();
        let pitch = (footprint.0.max(self.spacing.0), footprint.1.max(self.spacing.1));
        let mut done = 0;
        for (at, .., cell) in going {
            let Some(monitor) = self.monitors.iter().find(|m| m.bounds.contains(cell.left + ox, cell.top + oy)).or(self.monitors.first()) else { continue };
            let area = edges(&monitor.work.offset(-ox, -oy));
            let from = (cell.left, cell.top);
            // a full screen leaves the icon where it was
            let Some(to) = drop_grid::nearest(from, pitch, footprint, area, drop_grid::anchor(area, pitch, Some(from)), &blocked) else { continue };
            blocked.push((to.0, to.1, to.0 + footprint.0, to.1 + footprint.1));
            let name = self.items[at].shell.parsing_name.clone();
            self.place_loose_item(&name, to);
            self.layout.set_icon_page(&name, range); // placing puts it on the shown Range
            done += 1;
        }
        done
    }
}
