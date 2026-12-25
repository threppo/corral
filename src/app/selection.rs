//! Desktop-style multi-selection of icons (loose on the surface and inside groups): the pure rules.
//!
//! Icons are real desktop list-view items, so the selection follows Explorer's list-view
//! semantics (observed 2026-10-12: several icons can be selected and dragged together):
//! a plain click selects one item and clears the rest; Ctrl+click toggles; Shift+click selects the
//! range between the anchor and the clicked item in display order; pressing an already-selected
//! item keeps the selection so the whole set can be dragged, and only a release without a drag
//! collapses it; a rubber band selects the items it touches (Ctrl/Shift keeps the earlier set).
//! Everything here is free of window state so it can be unit tested; `input.rs` applies it.

use crate::geometry::Rect;
use crate::model::{GroupContent, Layout};

/// `MK_SHIFT` / `MK_CONTROL` in the `wParam` of a mouse message.
const MK_SHIFT: usize = 0x0004;
const MK_CONTROL: usize = 0x0008;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
}

impl Modifiers {
    /// Modifier keys carried by a mouse message (posted QA messages can set them, unlike key state).
    pub fn from_mouse_keys(wparam: usize) -> Self {
        Self { ctrl: wparam & MK_CONTROL != 0, shift: wparam & MK_SHIFT != 0 }
    }

    /// A press on empty space keeps the earlier selection (the band adds to it).
    pub fn keeps_selection(&self) -> bool {
        self.ctrl || self.shift
    }
}

/// What a left press on an item changes at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PressAction {
    /// Only the pressed item is selected.
    Replace,
    /// The pressed (unselected) item joins the selection (Ctrl).
    Add,
    /// The selection stays as it is (pressed item already selected); a drag moves all of it.
    Keep,
    /// Range from the anchor to the pressed item; `add` (Ctrl+Shift) keeps the earlier selection.
    Range { add: bool },
}

/// What the button release does when no drag happened in between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Release {
    /// Plain click on a selected item: it becomes the only selected item.
    CollapseToPressed,
    /// Ctrl+click on a selected item: it is deselected.
    DeselectPressed,
}

pub(super) fn plan_press(mods: Modifiers, pressed_selected: bool) -> (PressAction, Option<Release>) {
    if mods.shift {
        return (PressAction::Range { add: mods.ctrl }, None);
    }
    match (mods.ctrl, pressed_selected) {
        (true, true) => (PressAction::Keep, Some(Release::DeselectPressed)),
        (true, false) => (PressAction::Add, None),
        (false, true) => (PressAction::Keep, Some(Release::CollapseToPressed)),
        (false, false) => (PressAction::Replace, None),
    }
}

/// Identity of one selectable item: desktop/Corral items have `gate: None`, while each Folder Gate
/// owns its own listing (`gate: Some(group_id)`) so two Gates showing one folder keep independent
/// selection and focus highlights.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ItemKey {
    pub gate: Option<u64>,
    pub name: String,
}

impl ItemKey {
    pub fn new(gate: Option<u64>, name: impl Into<String>) -> Self {
        Self { gate, name: name.into() }
    }

    pub fn matches(&self, gate: Option<u64>, name: &str) -> bool {
        self.gate == gate && self.name.eq_ignore_ascii_case(name)
    }
}

/// Selection bookkeeping that is not a per-item flag (`Item::selected` holds the flags).
#[derive(Default)]
pub(super) struct State {
    /// Start of Shift ranges (last plain/Ctrl click).
    pub anchor: Option<ItemKey>,
    /// The item with the keyboard focus (last clicked); F2 renames only this one.
    pub focus: Option<ItemKey>,
    /// Outline `focus` in icon view even when it is not selected: Ctrl+arrows moved it there.
    pub focus_cue: bool,
    /// Deferred effect of the current press, applied on release when no drag started.
    pub release: Option<(Release, ItemKey)>,
    /// `(gate, lower-case name)` entries that stay selected under a band (Ctrl/Shift held at its start).
    pub band_base: Vec<(Option<u64>, String)>,
    /// Group whose body the current band was started in (`None` = the desktop surface).
    pub band_group: Option<u64>,
}

/// Items between `anchor` and `target` (inclusive) in `order`; `None` when one is not in it.
pub(super) fn range<'a>(order: &'a [String], anchor: &str, target: &str) -> Option<&'a [String]> {
    let a = order.iter().position(|n| n.eq_ignore_ascii_case(anchor))?;
    let t = order.iter().position(|n| n.eq_ignore_ascii_case(target))?;
    Some(&order[a.min(t)..=a.max(t)])
}

/// Indices of the `cells` the band touches. The band counts as one pixel larger on its far edges
/// so that a band dragged along a single row or column still hits.
pub(super) fn band_hits(band: Rect, cells: &[(usize, Rect)]) -> Vec<usize> {
    let band = Rect::new(band.left, band.top, band.right + 1, band.bottom + 1);
    cells.iter().filter(|(_, cell)| band.overlap_area(cell) > 0).map(|(i, _)| *i).collect()
}

/// Ctrl+A. For each item: whether it can be selected on this desktop or in this folder, and whether the place with the
/// keyboard shows it. With all of that place selected already, the rest of the desktop joins in; a folder has no rest.
pub(super) fn select_all(state: &[(bool, bool)], selected: &[bool], folder: bool) -> Vec<bool> {
    let here = || state.iter().zip(selected).filter(|((_, here), _)| *here);
    let wider = !folder && here().next().is_some() && here().all(|(_, selected)| *selected);
    state.iter().map(|&(any, here)| if wider { any } else { here }).collect()
}

/// Column-major reading order of loose icons (as on a desktop sorted by name and arranged in
/// columns): by cell column, then top to bottom. `items` = (key, cell origin).
pub(super) fn visual_order(items: &[(usize, (i32, i32))], cell: (i32, i32)) -> Vec<usize> {
    let mut sorted: Vec<&(usize, (i32, i32))> = items.iter().collect();
    let width = cell.0.max(1);
    sorted.sort_by_key(|(_, (x, y))| ((*x + width / 2).div_euclid(width), *y, *x));
    sorted.into_iter().map(|(i, _)| *i).collect()
}

/// Folder an item lives in, as a comparison key: the directory of a file-system path, or `::` for
/// namespace items such as This PC (children of the desktop root). Mirrors the "one parent folder"
/// rule of `dragdrop::begin_drag` and `ShellMenu::for_items`, which compare the parent pidls (the
/// user's and the public Desktop are different parents).
pub(super) fn parent_key(parsing_name: &str) -> String {
    if parsing_name.starts_with("::") {
        return "::".to_string();
    }
    let trimmed = parsing_name.trim_end_matches(['\\', '/']);
    match trimmed.rfind(['\\', '/']) {
        Some(at) => trimmed[..at].trim_end_matches(['\\', '/']).to_lowercase(),
        None => String::new(),
    }
}

/// Splits `names` by parent folder, keeping the order; the first set holds the first name.
pub(super) fn split_by_parent(names: &[String]) -> Vec<Vec<String>> {
    let mut sets: Vec<(String, Vec<String>)> = Vec::new();
    for name in names {
        let key = parent_key(name);
        match sets.iter_mut().find(|(k, _)| *k == key) {
            Some((_, set)) => set.push(name.clone()),
            None => sets.push((key, vec![name.clone()])),
        }
    }
    sets.into_iter().map(|(_, set)| set).collect()
}

/// The part of `names` that can travel in one shell data object / context menu together with
/// `pressed`: the names sharing its parent folder (order kept). The second value counts the others.
pub(super) fn sharing_parent_with(pressed: &str, names: &[String]) -> (Vec<String>, usize) {
    let key = parent_key(pressed);
    let kept: Vec<String> = names.iter().filter(|n| parent_key(n) == key).cloned().collect();
    let dropped = names.len() - kept.len();
    (kept, dropped)
}

/// Where an item sits, for keeping the dragged set's arrangement when it is dropped on the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Home {
    /// Loose icon: cell origin in client pixels.
    Loose((i32, i32)),
    /// Member of a group: grid column and row of its cell.
    Group { id: u64, col: i32, row: i32 },
}

/// Offsets (px) from the pressed item's drop origin for every item of a dragged set. Items that
/// share the pressed item's container keep their relative arrangement (loose: pixel offsets; group:
/// grid offsets in `cell` units); the rest are stacked in a column below, so no two overlap.
pub(super) fn loose_offsets(items: &[(String, Home)], pressed: usize, cell: (i32, i32)) -> Vec<(String, (i32, i32))> {
    let anchor = items[pressed].1;
    let aligned = |home: &Home| match (anchor, home) {
        (Home::Loose(p), Home::Loose(q)) => Some((q.0 - p.0, q.1 - p.1)),
        (Home::Group { id: a, col: pc, row: pr }, Home::Group { id: b, col, row }) if a == *b => Some(((col - pc) * cell.0, (row - pr) * cell.1)),
        _ => None,
    };
    let max_y = items.iter().filter_map(|(_, h)| aligned(h)).map(|o| o.1).max().unwrap_or(0).max(0);
    let mut stacked = 0;
    items
        .iter()
        .map(|(name, home)| match aligned(home) {
            Some(offset) => (name.clone(), offset),
            None => {
                stacked += 1;
                (name.clone(), (0, max_y + stacked * cell.1))
            }
        })
        .collect()
}

// ---- placing icons on the desktop surface (shared by drops and `arrange_loose`) ------------------

/// Index of the monitor whose `bounds` contain `point`, else the nearest one (`None` = no monitor).
pub(super) fn monitor_index_at(point: (i32, i32), bounds: &[Rect]) -> Option<usize> {
    let distance = |r: &Rect| {
        let dx = (r.left - point.0).max(0).max(point.0 - (r.right - 1)) as i64;
        let dy = (r.top - point.1).max(0).max(point.1 - (r.bottom - 1)) as i64;
        dx * dx + dy * dy
    };
    // `min_by_key` keeps the first of equal distances, so the containing (distance 0) monitor wins
    bounds.iter().enumerate().min_by_key(|(_, r)| distance(r)).map(|(i, _)| i)
}

/// Cell origin moved the shortest way so the whole `cell` lies inside `area` (a cell larger than
/// the area is pinned to its top-left corner).
pub(super) fn clamp_cell(origin: (i32, i32), cell: (i32, i32), area: &Rect) -> (i32, i32) {
    (origin.0.min(area.right - cell.0).max(area.left), origin.1.min(area.bottom - cell.1).max(area.top))
}

fn cell_rect(origin: (i32, i32), cell: (i32, i32)) -> Rect {
    Rect::new(origin.0, origin.1, origin.0 + cell.0, origin.1 + cell.1)
}

/// Rows of the column-major cell grid of `area` (as `arrange_loose` lays out icons).
pub(super) fn grid_rows(area: &Rect, cell: (i32, i32)) -> i32 {
    (area.height() / cell.1.max(1)).max(1)
}

/// Origin of grid slot `slot` (column-major: down the rows of a column, then the next column).
pub(super) fn grid_cell(area: &Rect, cell: (i32, i32), rows: i32, slot: i32) -> (i32, i32) {
    (area.left + (slot / rows) * cell.0, area.top + (slot % rows) * cell.1)
}

/// The first grid cell at or after slot `from` that overlaps nothing in `blocked`; a search that
/// ran past slot `limit` stops at the last cell tried (the caller accepts an overlap then).
/// Returns the cell origin and the next slot to try.
pub(super) fn first_free_grid_cell(area: &Rect, cell: (i32, i32), blocked: &[Rect], from: i32, limit: i32) -> ((i32, i32), i32) {
    let rows = grid_rows(area, cell);
    let mut slot = from;
    loop {
        let origin = grid_cell(area, cell, rows, slot);
        slot += 1;
        if !blocked.iter().any(|b| b.overlap_area(&cell_rect(origin, cell)) > 0) || slot > limit {
            return (origin, slot);
        }
    }
}

/// Items opened at once above this count are confirmed first. Explorer's own default of the
/// `MultipleInvokePromptMinimum` policy value is 15.
pub(super) const DEFAULT_MULTIPLE_INVOKE_PROMPT_MINIMUM: u32 = 15;

/// Whether opening `count` items at once needs the "Are you sure you want to open these N items?"
/// question (as in Explorer: more items than the minimum, never for a single item).
pub(super) fn needs_open_confirmation(count: usize, minimum: u32) -> bool {
    count > 1 && count as u64 > minimum as u64
}

/// Put `names` (in the given order) into group `id` at consecutive slots starting at `slot`
/// (clamped to the end). They are removed from wherever they were first, so `slot` is the final
/// position of the first one. References only: no file is touched.
pub(super) fn remaining_insertion_slot(order: &[String], names: &[String], slot: usize) -> usize {
    let removed = order.iter().take(slot).filter(|n| names.iter().any(|name| name.eq_ignore_ascii_case(n))).count();
    slot.saturating_sub(removed)
}

/// Map a visual `display_slot` in a Corral whose `display_order` hoists `pinned` items ahead of
/// unpinned items into the stored insertion index in `stored` (after `moving` is removed).
pub(super) fn display_slot_to_stored(
    stored: &[String],
    pinned: &[String],
    display_order: &[String],
    moving: &[String],
    display_slot: usize,
    is_list: bool,
) -> usize {
    if pinned.is_empty() {
        return if is_list {
            remaining_insertion_slot(display_order, moving, display_slot)
        } else {
            display_slot
        };
    }
    let is_pinned = |name: &str| pinned.iter().any(|p| p.eq_ignore_ascii_case(name));
    let is_moving = |name: &str| moving.iter().any(|m| m.eq_ignore_ascii_case(name));
    let pinned_displayed = display_order.iter().filter(|n| is_pinned(n)).count();
    let unpinned_before = if display_slot <= pinned_displayed {
        0
    } else {
        let unpinned_display = &display_order[pinned_displayed..];
        let rel = display_slot - pinned_displayed;
        if is_list {
            remaining_insertion_slot(unpinned_display, moving, rel)
        } else {
            rel
        }
    };
    let mut remaining_stored_len = 0usize;
    let mut unpinned_seen = 0usize;
    for name in stored {
        if is_moving(name) {
            continue;
        }
        if !is_pinned(name) {
            if unpinned_seen == unpinned_before {
                return remaining_stored_len;
            }
            unpinned_seen += 1;
        }
        remaining_stored_len += 1;
    }
    remaining_stored_len
}

/// Reorder already-pinned items inside `pinned` when dragged within the pinned prefix.
pub(super) fn reorder_pinned_items(
    pinned: &mut Vec<String>,
    names: &[String],
    display_slot: usize,
    is_list: bool,
) {
    let target = if is_list {
        remaining_insertion_slot(pinned, names, display_slot)
    } else {
        display_slot
    };
    let moved: Vec<String> = names
        .iter()
        .filter_map(|n| pinned.iter().find(|p| p.eq_ignore_ascii_case(n)).cloned())
        .collect();
    pinned.retain(|p| !names.iter().any(|n| n.eq_ignore_ascii_case(p)));
    let at = target.min(pinned.len());
    for (k, item) in moved.into_iter().enumerate() {
        pinned.insert(at + k, item);
    }
}

pub(super) fn insert_set(layout: &mut Layout, names: &[String], id: u64, slot: usize) {
    if !layout.groups.iter().any(|g| g.id == id && matches!(g.content, GroupContent::Items { .. })) {
        return;
    }
    for name in names {
        layout.loose.remove(&name.to_lowercase());
        layout.icon_pages.remove(&name.to_lowercase());
        for group in &mut layout.groups {
            if let GroupContent::Items { items } = &mut group.content {
                items.retain(|i| !i.eq_ignore_ascii_case(name));
            }
            if group.id != id {
                group.forget_item(name);
            }
        }
    }
    for (k, name) in names.iter().enumerate() {
        layout.insert_item(name, id, slot + k);
        // a drop into a Corral is the user's own placement (round-up-spec 3)
        if layout.group_of(name) == Some(id) {
            layout.mark_manual_now(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn ctrl_a_takes_the_place_first_and_never_a_folder_from_elsewhere() {
        // two icons of this Corral, one elsewhere on the desktop, one file of a Gate
        let state = [(true, true), (true, true), (true, false), (false, false)];
        assert_eq!(select_all(&state, &[false; 4], false), [true, true, false, false]);
        assert_eq!(select_all(&state, &[true, false, true, true], false), [true, true, false, false]);
        assert_eq!(select_all(&state, &[true, true, false, false], false), [true, true, true, false]);
        assert_eq!(select_all(&state, &[true, true, false, false], true), [true, true, false, false], "a folder has nothing wider");
        assert_eq!(select_all(&[(true, false)], &[false], false), [false], "an empty Corral");
    }

    #[test]
    fn list_insertion_line_accounts_for_the_rows_dragged_out() {
        let order = names(&["a", "b", "c", "d"]);
        let moving = names(&["a", "C"]);
        assert_eq!(remaining_insertion_slot(&order, &moving, 0), 0);
        assert_eq!(remaining_insertion_slot(&order, &moving, 1), 0);
        assert_eq!(remaining_insertion_slot(&order, &moving, 3), 1);
        assert_eq!(remaining_insertion_slot(&order, &moving, 4), 2);
        let mut layout = Layout::new();
        let id = layout.add_group("List".into(), "m".into(), Rect::new(0, 0, 200, 200), GroupContent::Items { items: order.clone() });
        insert_set(&mut layout, &moving, id, remaining_insertion_slot(&order, &moving, 3));
        let GroupContent::Items { items } = &layout.groups[0].content else { panic!() };
        assert_eq!(items, &names(&["b", "a", "C", "d"]));
    }

    #[test]
    fn pinned_corral_display_slot_maps_to_exact_stored_position() {
        // Stored order interleaves pinned (P1, P2) and unpinned (A, B, C).
        // Displayed order hoists pinned first: [P1, P2, A, B, C].
        let stored = names(&["A", "P1", "B", "P2", "C"]);
        let pinned = names(&["P1", "P2"]);
        let display = names(&["P1", "P2", "A", "B", "C"]);

        // Drag C to displayed slot 3 (B's cell) in icon grid -> lands between A and B.
        let slot = display_slot_to_stored(&stored, &pinned, &display, &names(&["C"]), 3, false);
        let mut layout = Layout::new();
        let id = layout.add_group("Pinned".into(), "m".into(), Rect::new(0, 0, 200, 200), GroupContent::Items { items: stored.clone() });
        layout.groups[0].pinned_items = pinned.clone();
        insert_set(&mut layout, &names(&["C"]), id, slot);
        let GroupContent::Items { items } = &layout.groups[0].content else { panic!() };
        let unpinned_after: Vec<&str> = items.iter().filter(|n| !pinned.contains(n)).map(String::as_str).collect();
        assert_eq!(unpinned_after, vec!["A", "C", "B"]);
        assert_eq!(layout.groups[0].pinned_items, pinned);

        // Drag C to displayed slot 2 (before A) -> lands ahead of A.
        let slot0 = display_slot_to_stored(&stored, &pinned, &display, &names(&["C"]), 2, false);
        assert_eq!(slot0, 0);

        // Drag A to displayed slot 4 (end, C's cell) -> lands after C.
        let slot_end = display_slot_to_stored(&stored, &pinned, &display, &names(&["A"]), 4, false);
        assert_eq!(slot_end, 4);

        // Reordering pinned items within the pinned section updates pinned_items order.
        let mut p = names(&["P1", "P2", "P3"]);
        reorder_pinned_items(&mut p, &names(&["P3"]), 0, false);
        assert_eq!(p, names(&["P3", "P1", "P2"]));
    }

    #[test]
    fn modifiers_come_from_mouse_keys() {
        assert_eq!(Modifiers::from_mouse_keys(0x0001), Modifiers { ctrl: false, shift: false });
        assert_eq!(Modifiers::from_mouse_keys(0x0009), Modifiers { ctrl: true, shift: false });
        assert_eq!(Modifiers::from_mouse_keys(0x0005), Modifiers { ctrl: false, shift: true });
        assert!(Modifiers { ctrl: true, shift: false }.keeps_selection());
        assert!(!Modifiers::default().keeps_selection());
    }

    #[test]
    fn press_plans_follow_explorer() {
        let none = Modifiers::default();
        let ctrl = Modifiers { ctrl: true, shift: false };
        let shift = Modifiers { ctrl: false, shift: true };
        let both = Modifiers { ctrl: true, shift: true };
        assert_eq!(plan_press(none, false), (PressAction::Replace, None));
        // already selected: nothing collapses before a possible drag
        assert_eq!(plan_press(none, true), (PressAction::Keep, Some(Release::CollapseToPressed)));
        assert_eq!(plan_press(ctrl, false), (PressAction::Add, None));
        assert_eq!(plan_press(ctrl, true), (PressAction::Keep, Some(Release::DeselectPressed)));
        assert_eq!(plan_press(shift, true), (PressAction::Range { add: false }, None));
        assert_eq!(plan_press(both, false), (PressAction::Range { add: true }, None));
    }

    #[test]
    fn range_runs_in_display_order_either_direction() {
        let order = names(&["a", "b", "c", "d", "e"]);
        assert_eq!(range(&order, "b", "d").unwrap(), &names(&["b", "c", "d"])[..]);
        assert_eq!(range(&order, "D", "B").unwrap(), &names(&["b", "c", "d"])[..]);
        assert_eq!(range(&order, "c", "c").unwrap(), &names(&["c"])[..]);
        assert!(range(&order, "x", "c").is_none());
        assert!(range(&order, "c", "x").is_none());
    }

    #[test]
    fn band_hits_touching_cells_only() {
        let cells = vec![
            (0, Rect::new(0, 0, 100, 100)),
            (1, Rect::new(100, 0, 200, 100)),
            (2, Rect::new(0, 100, 100, 200)),
            (3, Rect::new(100, 100, 200, 200)),
        ];
        assert_eq!(band_hits(Rect::new(50, 50, 150, 150), &cells), vec![0, 1, 2, 3]);
        assert_eq!(band_hits(Rect::new(10, 10, 40, 40), &cells), vec![0]);
        assert_eq!(band_hits(Rect::new(110, 10, 190, 90), &cells), vec![1]);
        assert!(band_hits(Rect::new(300, 300, 400, 400), &cells).is_empty());
        // a band dragged along one row has no height but still hits the cells under it
        assert_eq!(band_hits(Rect::new(10, 50, 150, 50), &cells), vec![0, 1]);
        // edges that only touch do not hit
        assert_eq!(band_hits(Rect::new(10, 10, 99, 99), &cells), vec![0]);
    }

    #[test]
    fn loose_reading_order_is_column_major() {
        // two columns (x 0 and 100), icons at rows 0 and 100; entries given scrambled
        let items = vec![(0, (100, 100)), (1, (0, 100)), (2, (100, 0)), (3, (0, 0)), (4, (3, 50))];
        assert_eq!(visual_order(&items, (100, 100)), vec![3, 4, 1, 2, 0]);
    }

    #[test]
    fn parent_keys_separate_user_and_public_desktop() {
        let user = r"C:\Users\me\Desktop\a.txt";
        let public = r"C:\Users\Public\Desktop\b.lnk";
        assert_ne!(parent_key(user), parent_key(public));
        assert_eq!(parent_key(user), parent_key(r"c:\users\ME\desktop\Other.txt"));
        assert_eq!(parent_key(r"C:\Users\me\Desktop\folder\"), parent_key(user), "a folder shares the parent of its siblings");
        assert_eq!(parent_key("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), parent_key("::{645FF040-5081-101B-9F08-00AA002F954E}"));
        assert_ne!(parent_key("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), parent_key(user));
    }

    #[test]
    fn drag_set_keeps_the_pressed_items_parent_only() {
        let all = names(&[r"C:\Users\me\Desktop\a.txt", r"C:\Users\Public\Desktop\b.lnk", r"C:\Users\me\Desktop\c.txt"]);
        let (kept, dropped) = sharing_parent_with(&all[0], &all);
        assert_eq!(kept, names(&[r"C:\Users\me\Desktop\a.txt", r"C:\Users\me\Desktop\c.txt"]));
        assert_eq!(dropped, 1);
        let (kept, dropped) = sharing_parent_with(&all[1], &all);
        assert_eq!(kept, names(&[r"C:\Users\Public\Desktop\b.lnk"]));
        assert_eq!(dropped, 2);
        let sets = split_by_parent(&all);
        assert_eq!(sets.len(), 2);
        assert_eq!(sets[0].len(), 2);
        assert_eq!(sets[1], names(&[r"C:\Users\Public\Desktop\b.lnk"]));
    }

    #[test]
    fn loose_items_keep_their_relative_offsets() {
        let items = vec![
            ("p".to_string(), Home::Loose((200, 300))),
            ("q".to_string(), Home::Loose((200, 400))),
            ("r".to_string(), Home::Loose((100, 300))),
        ];
        let offsets = loose_offsets(&items, 0, (100, 100));
        assert_eq!(offsets, vec![("p".to_string(), (0, 0)), ("q".to_string(), (0, 100)), ("r".to_string(), (-100, 0))]);
    }

    #[test]
    fn group_members_keep_their_grid_and_strangers_stack_below() {
        let items = vec![
            ("p".to_string(), Home::Group { id: 1, col: 1, row: 0 }),
            ("q".to_string(), Home::Group { id: 1, col: 2, row: 1 }),
            ("s".to_string(), Home::Group { id: 2, col: 0, row: 0 }),
            ("t".to_string(), Home::Loose((5, 5))),
        ];
        let offsets = loose_offsets(&items, 0, (100, 80));
        assert_eq!(
            offsets,
            vec![("p".to_string(), (0, 0)), ("q".to_string(), (100, 80)), ("s".to_string(), (0, 160)), ("t".to_string(), (0, 240))]
        );
        let rects: Vec<(i32, i32)> = offsets.iter().map(|(_, o)| *o).collect();
        for (i, a) in rects.iter().enumerate() {
            assert!(rects.iter().skip(i + 1).all(|b| a != b), "no two icons share a cell");
        }
    }

    // ---- loose placement -------------------------------------------------------------------

    const CELL: (i32, i32) = (100, 80);

    #[test]
    fn clamp_pulls_a_cell_back_into_the_area() {
        let area = Rect::new(0, 0, 1000, 800);
        assert_eq!(clamp_cell((300, 200), CELL, &area), (300, 200));
        assert_eq!(clamp_cell((-50, -10), CELL, &area), (0, 0));
        assert_eq!(clamp_cell((990, 790), CELL, &area), (900, 720), "whole cell stays inside");
        assert_eq!(clamp_cell((5000, 5000), CELL, &area), (900, 720));
        // an area smaller than a cell pins the cell to its top-left corner
        assert_eq!(clamp_cell((50, 50), CELL, &Rect::new(10, 20, 60, 70)), (10, 20));
    }

    #[test]
    fn the_monitor_under_the_cursor_decides_the_area() {
        // second monitor left of the primary (negative coordinates), third one above
        let bounds = [Rect::new(0, 0, 1920, 1080), Rect::new(-1280, 0, 0, 1024), Rect::new(0, -1080, 1920, 0)];
        assert_eq!(monitor_index_at((100, 100), &bounds), Some(0));
        assert_eq!(monitor_index_at((-1, 500), &bounds), Some(1));
        assert_eq!(monitor_index_at((-1280, 0), &bounds), Some(1));
        assert_eq!(monitor_index_at((1000, -1), &bounds), Some(2));
        // outside every monitor: the nearest one
        assert_eq!(monitor_index_at((-3000, 400), &bounds), Some(1));
        assert_eq!(monitor_index_at((5000, 5000), &bounds), Some(0));
        assert_eq!(monitor_index_at((0, 0), &[]), None);
    }

    #[test]
    fn grid_search_for_arrange_loose_skips_blocked_cells() {
        let area = Rect::new(0, 0, 300, 160); // 2 rows x 3 columns of CELL
        let blocked = [cell_rect((0, 0), CELL), cell_rect((0, 80), CELL)];
        let (first, next) = first_free_grid_cell(&area, CELL, &blocked, 0, 10_000);
        assert_eq!(first, (100, 0), "column 0 is taken, the search continues in column 1");
        assert_eq!(next, 3);
        let (second, _) = first_free_grid_cell(&area, CELL, &blocked, next, 10_000);
        assert_eq!(second, (100, 80));
        // everything blocked: the search stops at the limit with the last cell tried
        let (last, next) = first_free_grid_cell(&area, CELL, &[area], 0, 4);
        assert_eq!(next, 5);
        assert_eq!(last, grid_cell(&area, CELL, 2, 4));
    }

    #[test]
    fn many_items_open_only_after_confirmation() {
        assert!(!needs_open_confirmation(1, DEFAULT_MULTIPLE_INVOKE_PROMPT_MINIMUM));
        assert!(!needs_open_confirmation(15, DEFAULT_MULTIPLE_INVOKE_PROMPT_MINIMUM));
        assert!(needs_open_confirmation(16, DEFAULT_MULTIPLE_INVOKE_PROMPT_MINIMUM));
        assert!(needs_open_confirmation(3, 2), "a lower policy value prompts earlier");
        assert!(!needs_open_confirmation(1, 0), "never for a single item");
        assert!(needs_open_confirmation(2, 0));
    }

    fn layout_with(items: &[&str]) -> (Layout, u64) {
        let mut layout = Layout::new();
        let id = layout.add_group("G".into(), "m".into(), Rect::default(), GroupContent::Items { items: names(items) });
        (layout, id)
    }

    fn items_of(layout: &Layout, id: u64) -> Vec<String> {
        match &layout.groups.iter().find(|g| g.id == id).unwrap().content {
            GroupContent::Items { items } => items.clone(),
            GroupContent::Portal { .. } | GroupContent::Notes { .. } => Vec::new(),
        }
    }

    #[test]
    fn set_is_inserted_at_consecutive_slots() {
        let (mut layout, id) = layout_with(&["a", "b", "c", "d"]);
        // move b and d to slot 0
        insert_set(&mut layout, &names(&["b", "d"]), id, 0);
        assert_eq!(items_of(&layout, id), names(&["b", "d", "a", "c"]));
        // move the first two to slot 2 (final position of the first one)
        insert_set(&mut layout, &names(&["b", "d"]), id, 2);
        assert_eq!(items_of(&layout, id), names(&["a", "c", "b", "d"]));
        // a slot past the end appends, still consecutive
        insert_set(&mut layout, &names(&["a", "c"]), id, 9);
        assert_eq!(items_of(&layout, id), names(&["b", "d", "a", "c"]));
    }

    #[test]
    fn set_from_other_homes_joins_the_group_once() {
        let (mut layout, id) = layout_with(&["a"]);
        let other = layout.add_group("H".into(), "m".into(), Rect::default(), GroupContent::Items { items: names(&["x", "y"]) });
        layout.place_loose("L", crate::model::LoosePosition { monitor: "m".into(), x: 1, y: 2 });
        insert_set(&mut layout, &names(&["x", "L"]), id, 1);
        assert_eq!(items_of(&layout, id), names(&["a", "x", "L"]));
        assert_eq!(items_of(&layout, other), names(&["y"]));
        assert!(layout.loose_position("L").is_none(), "a grouped item has no loose position");
    }

    #[test]
    fn set_into_a_portal_changes_nothing() {
        let mut layout = Layout::new();
        let portal = layout.add_group("P".into(), "m".into(), Rect::default(), GroupContent::Portal { path: "C:\\x".into() });
        layout.place_loose("L", crate::model::LoosePosition { monitor: "m".into(), x: 1, y: 2 });
        insert_set(&mut layout, &names(&["L"]), portal, 0);
        assert!(layout.loose_position("L").is_some());
    }

    #[test]
    fn item_key_separates_two_gates_showing_the_same_path() {
        let g1 = ItemKey::new(Some(10), r"C:\Downloads\Report.pdf");
        let g2 = ItemKey::new(Some(20), r"C:\Downloads\Report.pdf");
        let desktop = ItemKey::new(None, r"C:\Downloads\Report.pdf");
        assert!(g1.matches(Some(10), r"c:\downloads\report.pdf"));
        assert!(!g1.matches(Some(20), r"C:\Downloads\Report.pdf"));
        assert!(!g1.matches(None, r"C:\Downloads\Report.pdf"));
        assert_ne!(g1, g2);
        assert_ne!(g1, desktop);
    }
}
