//! Sections in the running app: headings, their menus, naming, and drops into them (docs/design/sections-spec.md).
use super::metrics::{Grid, Heads};
use super::range_menu::menu_text;
use super::{App, log};
use crate::geometry::{Rect, to_dip, to_px};
use crate::model::{Group, GroupContent, RollState};
use crate::render::{Align, Ctx, RectF, Rgba, TextStyle, measure_text_styled};
use crate::sections::{self, MAX, Sections};
use crate::style;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

/// Command ids the "Move to section" submenu takes, counted from the base the item menu gives it.
pub(super) const COMMANDS: usize = 0x20;
const NEW: usize = 0x1F;

fn shown_title(title: &str) -> &str { if title.is_empty() { crate::lang::tr("Unnamed section") } else { title } }

impl App {
    fn group(&self, id: u64) -> Option<&Group> { self.layout.groups.iter().find(|g| g.id == id) }

    /// The headings of `group`: a Corral's own, or those of the folder a Gate shows now. A Gate that is still opening its folder,
    /// or cannot, has none to show.
    pub(super) fn sections_of<'a>(&'a self, group: &'a Group) -> &'a Sections {
        match &group.content {
            GroupContent::Items { .. } => &group.sections,
            GroupContent::Portal { .. } => self.shown_folder(group.id).map_or(&sections::NONE, |folder| self.layout.folder_sections(folder)),
            GroupContent::Notes { .. } => &sections::NONE,
        }
    }

    fn sections(&self, id: u64) -> &Sections { self.group(id).map_or(&sections::NONE, |g| self.sections_of(g)) }

    /// The folder Gate `id` shows, once its files are there.
    fn shown_folder(&self, id: u64) -> Option<&str> {
        self.portals.get(&id).filter(|v| v.loaded && v.error.is_none())?;
        self.portal_current_path(id)
    }

    fn edit_sections<R>(&mut self, id: u64, edit: impl FnOnce(&mut Sections) -> R) -> Option<R> {
        if matches!(self.group(id)?.content, GroupContent::Items { .. }) { return self.layout.group_mut(id).map(|g| edit(&mut g.sections)); }
        let folder = self.shown_folder(id)?.to_string();
        // the files are listed, so an entry without a file is one that went away
        let there: Vec<String> = self.items.iter().filter(|i| i.gate == Some(id)).map(|i| i.shell.parsing_name.clone()).collect();
        Some(self.layout.edit_folder_sections(&folder, |s| {
            // a Gate that gathers more folders around this one keeps their files in the same list
            s.retain_items(|n| there.iter().any(|t| t.eq_ignore_ascii_case(n)) || crate::portal::parent(n).is_some_and(|p| !crate::portal::same_folder(&p, &folder)));
            edit(s)
        }))
    }

    /// Whether `name` is one of the icons of Corral or Gate `id`.
    pub(super) fn shows_item(&self, id: u64, name: &str) -> bool {
        self.layout.group_of(name) == Some(id) || self.items.iter().any(|i| i.gate == Some(id) && i.shell.parsing_name.eq_ignore_ascii_case(name))
    }

    pub(super) fn has_sections(&self, id: u64) -> bool { !self.sections(id).is_empty() }

    /// Whether "New section" is offered for Corral or Gate `id`: `None` = not at all, `Some(false)` = greyed, it has them all.
    pub(super) fn new_section_offer(&self, id: u64) -> Option<bool> {
        let can = match self.group(id)?.content {
            GroupContent::Items { .. } => true,
            GroupContent::Portal { .. } => self.shown_folder(id).is_some(),
            GroupContent::Notes { .. } => false,
        };
        (can && !self.layout.desktop_locked).then(|| self.sections(id).len() < MAX)
    }

    pub(super) fn group_heads(&self, id: u64) -> Heads {
        let Some(g) = self.group(id) else { return Heads::default() };
        let sections = self.sections_of(g);
        if sections.is_empty() { return Heads::default(); }
        let parts: Vec<usize> = self.group_members(g).iter().map(|i| sections.part_of(&i.shell.parsing_name)).collect();
        Heads::new(&parts, sections.len(), !self.group_search.is_filtered(id))
    }

    /// The icons `part` of Corral `id` shows, in order.
    pub(super) fn part_order(&self, id: u64, part: usize) -> Vec<String> {
        let sections = self.sections(id);
        self.container_order(Some(id)).into_iter().filter(|n| sections.part_of(n) == part).collect()
    }

    fn section_grid(&self, id: u64) -> Option<(Grid, u32)> {
        let g = self.group(id)?;
        let body = self.groups.iter().find(|w| w.id == id)?.body;
        let dpi = self.group_dpi(id);
        Some((self.group_grid(id, dpi, body, g.scroll), dpi))
    }

    /// The section whose heading is at `point` of window `index`.
    pub(super) fn section_at(&self, index: usize, point: (i32, i32)) -> Option<usize> {
        let id = self.groups[index].id;
        if !self.has_sections(id) || self.body_hidden(id) || !self.groups[index].body.contains(point.0, point.1) { return None; }
        self.section_grid(id)?.0.head_at(point)
    }

    pub(super) fn draw_section_heads(&self, ctx: &Ctx, group: &Group, grid: &Grid, body: Rect, label: u32) -> windows::core::Result<()> {
        let scale = grid.dpi as f32 / 96.0;
        let [r, g, b] = crate::camouflage::runtime::colorref_rgb(label);
        let light = r as u32 + g as u32 + b as u32 > 3 * 127;
        let sections = self.sections_of(group);
        for (block, section) in grid.heads.iter() {
            let head = grid.head_rect(block);
            if head.bottom <= body.top || head.top >= body.bottom { continue; }
            let text = self.private_text(sections.get(section).map_or("", |s| s.title.as_str()));
            let style = TextStyle { family: style::FONT, size_px: 12.0 * scale, weight: 600, color: Rgba::new(r, g, b, 255), align: Align::Left,
                shadow: light.then_some(Rgba::new(0, 0, 0, 140)) };
            let (left, right) = (head.left as f32 + 10.0 * scale, head.right as f32 - 10.0 * scale);
            let wide = measure_text_styled(&text, style.family, style.size_px, style.weight, false).map_or(0.0, |m| m.0.ceil());
            let end = (left + wide + 1.0).min(right);
            if !text.is_empty() { ctx.draw_text(&text, RectF::new(left, head.top as f32, end, head.bottom as f32), &style)?; }
            let line = if text.is_empty() { left } else { end + 8.0 * scale };
            let y = ((head.top + head.bottom) / 2) as f32;
            if line < right { ctx.fill_rect(RectF::new(line, y, right, y + scale.round().max(1.0)), Rgba::new(r, g, b, 70))?; }
        }
        Ok(())
    }

    /// Icons dropped at `local` of a Corral with sections. False = nothing to do (the order there belongs to the sorting).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn drop_in_section(&mut self, id: u64, names: &[String], source: Option<u64>, start: (i32, i32), screen: (i32, i32), local: (i32, i32)) -> bool {
        let Some((grid, _)) = self.section_grid(id) else { return false };
        let count = self.container_order(Some(id)).len();
        let (block, slot) = grid.drop_target(local, count);
        let part = grid.part(block);
        let Some(g) = self.group(id) else { return false };
        if matches!(g.content, GroupContent::Portal { .. }) { return self.move_to_section(id, names, part); }
        // only a move inside one section argues with the sorting
        if source == Some(id) && names.iter().all(|n| g.sections.part_of(n) == part) {
            if grid.is_list() && crate::sorting::is_maintained(g.sort_method, g.sort_flags) { return false; }
            self.sorted_move(id, start, screen);
        }
        let order = self.part_order(id, part);
        let slot = slot - grid.slots(block, slot).start;
        log(&format!("drop of {} item(s) into group {id}, part {part} at {slot}", names.len()));
        self.push_undo_before("Arrange icons in Corral");
        sections::place(&mut self.layout, names, id, part, &order, slot, grid.is_list());
        for name in names { self.layout.mark_manual_now(name); }
        true
    }

    /// Move icons `names` of Corral or Gate `id` to the end of `part`. False = they are all there already.
    fn move_to_section(&mut self, id: u64, names: &[String], part: usize) -> bool {
        let sections = self.sections(id);
        let names: Vec<String> = names.iter().filter(|n| sections.part_of(n) != part).cloned().collect();
        if names.is_empty() { return false; }
        log(&format!("{} item(s) of group {id} go to part {part}", names.len()));
        self.push_undo_before("Move icons to section");
        if self.group(id).is_some_and(|g| matches!(g.content, GroupContent::Items { .. })) {
            let order = self.part_order(id, part);
            sections::place(&mut self.layout, &names, id, part, &order, order.len(), false);
        } else {
            self.edit_sections(id, |s| s.set_part(&names, part)); // the order there is the Gate's sorting
        }
        true
    }

    /// Files dropped at `screen` of Gate `id` land in its folder; they also join the section they were dropped on. `names` are their
    /// expected paths. A file the Gate shows already keeps its place: the new one may have got another name.
    pub(super) fn gate_drop_section(&mut self, id: u64, names: &[String], screen: (i32, i32)) {
        let Some(at) = self.groups.iter().find(|g| g.id == id).map(|g| self.to_screen((g.rect.left, g.rect.top))) else { return };
        let Some((grid, _)) = self.section_grid(id).filter(|g| !g.0.heads.is_empty()) else { return };
        let point = (screen.0 - at.0, screen.1 - at.1);
        if !grid.body.contains(point.0, point.1) { return; }
        let part = grid.part(grid.drop_target(point, self.container_order(Some(id)).len()).0);
        let Some(folder) = self.shown_folder(id).map(str::to_string) else { return };
        let new: Vec<String> = names.iter().filter(|n| !self.shows_item(id, n)).cloned().collect();
        if part == 0 || new.is_empty() { return; }
        log(&format!("{} file(s) for the folder of Gate {id} go to part {part}", new.len()));
        self.layout.edit_folder_sections(&folder, |s| s.set_part(&new, part));
        self.record_desk_edit();
        self.save();
    }

    fn sections_changed(&mut self) {
        self.record_desk_edit();
        self.save();
        self.refresh_all();
    }

    /// Add a section with `items` to Corral `id` and ask for its name in place.
    pub(super) fn new_section(&mut self, id: u64, items: &[String]) {
        if self.new_section_offer(id) != Some(true) { return; }
        self.finish_naming(true);
        self.push_undo_before(crate::lang::tr("New section"));
        let Some(part) = self.edit_sections(id, |s| s.add(crate::lang::tr(sections::DEFAULT_TITLE), items)).flatten() else { return };
        log(&format!("group {id}: section {} added with {} icon(s)", part - 1, items.len()));
        if self.group(id).is_some_and(|g| !crate::tabs::body_visible(&self.layout.groups, g)) { self.select_tab(id); }
        if self.group(id).is_some_and(|g| g.roll != RollState::Expanded) { self.toggle_roll(id); }
        if self.group_search.is_filtered(id) { self.close_group_search(id); }
        self.sections_changed();
        self.begin_section_naming(id, part - 1);
    }

    pub(super) fn begin_section_naming(&mut self, id: u64, section: usize) {
        if self.layout.desktop_locked { return; }
        self.finish_naming(true);
        self.show_section(id, section);
        let Some((grid, dpi)) = self.section_grid(id) else { return };
        let Some((block, _)) = grid.heads.iter().find(|h| h.1 == section) else { return };
        let Some(title) = self.sections(id).get(section).map(|s| s.title.clone()) else { return };
        let Some(at) = self.groups.iter().find(|g| g.id == id).map(|g| (g.rect.left, g.rect.top)) else { return };
        let head = grid.head_rect(block).offset(at.0, at.1);
        let inset = to_px(6, dpi);
        self.open_name_edit(id, &title, Rect::new(head.left + inset, head.top + 2, head.right - inset, head.bottom - 2), false);
        if self.naming.is_some() { self.naming_section = Some(section); }
    }

    /// Scroll the heading, and a row under it, into view.
    fn show_section(&mut self, id: u64, section: usize) {
        let Some((grid, dpi)) = self.section_grid(id) else { return };
        let Some((block, _)) = grid.heads.iter().find(|h| h.1 == section) else { return };
        let count = self.container_order(Some(id)).len();
        let head = grid.head_rect(block);
        let bottom = head.bottom + if grid.slots(block, count).is_empty() { 0 } else { grid.m.cell_h_px.min(grid.body.height() - head.height()).max(0) };
        let by = if head.top < grid.body.top { head.top - grid.body.top } else { (bottom - grid.body.bottom).max(0) };
        let px = (grid.scroll_px + by).clamp(0, grid.max_scroll_px(count));
        if px == grid.scroll_px { return; }
        if let Some(g) = self.layout.group_mut(id) { g.scroll = to_dip(px, dpi); }
        if let Some(bar) = self.scrollbars.get(&id) { bar.seed(px, dpi); }
        self.drop_item_hover(id);
        self.rerender_group(id);
    }

    /// Store the name typed into the heading's text box.
    pub(super) fn name_section(&mut self, id: u64, section: usize, text: &str) {
        let title = sections::clean_title(text);
        if self.sections(id).get(section).is_none_or(|s| s.title == title) { return; }
        self.push_undo_before(crate::lang::tr("Rename section"));
        self.edit_sections(id, |s| if let Some(s) = s.get_mut(section) { s.title = title });
        self.record_desk_edit();
        self.save();
    }

    /// The menu of a heading.
    pub(super) fn show_section_menu(&mut self, id: u64, section: usize, owner: HWND, screen: (i32, i32)) {
        if self.layout.desktop_locked { return; }
        let sections = self.sections(id).clone();
        if section >= sections.len() { return; }
        let grey = |on: bool| if on { MF_STRING } else { MF_STRING | MF_GRAYED };
        let picked = unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            let _ = AppendMenuW(menu, MF_STRING, 1, &crate::lang::w("Rename section"));
            let _ = AppendMenuW(menu, grey(section > 0), 2, &crate::lang::w("Move section up"));
            let _ = AppendMenuW(menu, grey(section + 1 < sections.len()), 3, &crate::lang::w("Move section down"));
            let _ = AppendMenuW(menu, grey(sections.len() < MAX), 4, &crate::lang::w("New section"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, 5, &crate::lang::w("Remove heading, keep icons"));
            let _ = SetForegroundWindow(owner);
            let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, screen.0, screen.1, 0, owner, None).0;
            let _ = DestroyMenu(menu);
            picked
        };
        // the menu pumps messages: only go on with the sections it was opened for
        if self.layout.desktop_locked || *self.sections(id) != sections { return; }
        match picked {
            1 => self.begin_section_naming(id, section),
            2 | 3 => {
                self.push_undo_before("Move section");
                let to = if picked == 2 { section - 1 } else { section + 1 };
                self.edit_sections(id, |s| s.swap(section, to));
                self.sections_changed();
                self.show_section(id, to);
            }
            4 => self.new_section(id, &[]),
            5 => {
                self.push_undo_before("Remove section");
                self.edit_sections(id, |s| s.remove_heading(section));
                self.clamp_metric_scrolls();
                self.sections_changed();
            }
            _ => {}
        }
    }

    /// "Move to section" in the menu of icons `names` of Corral `id`.
    pub(super) fn append_item_section_menu(&self, menu: HMENU, base: usize, id: u64, names: &[String]) {
        let sections = self.sections(id);
        unsafe {
            let Ok(sub) = CreatePopupMenu() else { return };
            if !sections.is_empty() {
                let _ = AppendMenuW(sub, MF_STRING, base, &crate::lang::w("No section"));
                for (n, s) in sections.iter().enumerate().take(MAX) { let _ = AppendMenuW(sub, MF_STRING, base + n + 1, &menu_text(shown_title(&s.title))); }
                let part = sections.part_of(&names[0]);
                if part <= MAX && names.iter().all(|n| sections.part_of(n) == part) {
                    let _ = CheckMenuRadioItem(sub, (base + part) as u32, (base + part) as u32, (base + part) as u32, MF_BYCOMMAND.0);
                }
                let _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
            }
            let _ = AppendMenuW(sub, if sections.len() < MAX { MF_STRING } else { MF_STRING | MF_GRAYED }, base + NEW, &crate::lang::w("New section"));
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, &crate::lang::w("Move to section"));
        }
    }

    /// Run a choice of [`App::append_item_section_menu`]; `offset` = id - base.
    pub(super) fn item_section_command(&mut self, offset: usize, id: u64, names: &[String]) {
        let names: Vec<String> = names.iter().filter(|n| self.shows_item(id, n)).cloned().collect();
        if self.layout.desktop_locked || names.is_empty() { return; }
        if offset == NEW { return self.new_section(id, &names); }
        if offset <= self.sections(id).len() && self.move_to_section(id, &names, offset) { self.sections_changed(); }
    }
}
