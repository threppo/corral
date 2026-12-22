//! Sections: named headings inside a Corral or a Folder Gate (docs/design/sections-spec.md). A section lists its icons by name;
//! the order inside it still comes from the Corral's own icon list or the Gate's sorting, so pinning works in every section.
//! A Gate's sections belong to the folder it shows and are kept here only: no file moves for them.
use crate::model::{Group, GroupContent, Layout};
use crate::view_state::folder_key;
use serde::{Deserialize, Serialize};

/// Sections one Corral can have.
pub const MAX: usize = 12;
/// Characters of a heading that are kept.
pub const MAX_TITLE: usize = 60;
pub const DEFAULT_TITLE: &str = "New section";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<String>,
}

pub fn clean_title(text: &str) -> String {
    text.trim().chars().take(MAX_TITLE).collect::<String>().trim_end().to_string()
}

/// The headings of one Corral, or of one folder a Folder Gate shows, top to bottom.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Sections(Vec<Section>);

/// What everything without headings has.
pub static NONE: Sections = Sections(Vec::new());

impl std::ops::Deref for Sections {
    type Target = Vec<Section>;
    fn deref(&self) -> &Vec<Section> { &self.0 }
}

impl std::ops::DerefMut for Sections {
    fn deref_mut(&mut self) -> &mut Vec<Section> { &mut self.0 }
}

impl Sections {
    /// Named here (not only through the `Vec`) for serde's `skip_serializing_if`.
    pub fn is_empty(&self) -> bool { self.0.is_empty() }

    /// Which part shows `item`: 0 = above the first heading, n = section n - 1.
    pub fn part_of(&self, item: &str) -> usize {
        self.iter().position(|s| s.items.iter().any(|i| i.eq_ignore_ascii_case(item))).map_or(0, |n| n + 1)
    }

    pub fn set_part(&mut self, items: &[String], part: usize) {
        self.retain_items(|i| !items.iter().any(|n| n.eq_ignore_ascii_case(i)));
        if let Some(section) = part.checked_sub(1).and_then(|n| self.get_mut(n)) { section.items.extend_from_slice(items); }
    }

    /// Drop the entries of icons that are not there any more.
    pub fn retain_items(&mut self, keep: impl Fn(&str) -> bool) {
        for section in self.iter_mut() { section.items.retain(|i| keep(i)); }
    }

    /// Append a section holding `items`; its part number, `None` when there is no room.
    pub fn add(&mut self, title: &str, items: &[String]) -> Option<usize> {
        if self.len() >= MAX { return None; }
        self.push(Section { title: clean_title(title), items: Vec::new() });
        let part = self.len();
        self.set_part(items, part);
        Some(part)
    }

    /// Remove a heading. Its icons stay, in the section before it (above the first heading when there is none).
    pub fn remove_heading(&mut self, section: usize) {
        if section >= self.len() { return; }
        let removed = self.remove(section);
        self.set_part(&removed.items, section);
    }

    /// A file got a new name: it stays where it is. True when it was in a section.
    pub fn rename_item(&mut self, old: &str, new: &str) -> bool {
        let part = self.part_of(old);
        if part == 0 { return false; }
        self.set_part(&[old.to_string()], 0);
        self.set_part(&[new.to_string()], part);
        true
    }
}

impl Group {
    /// `item` left this Corral.
    pub fn forget_item(&mut self, item: &str) {
        self.pinned_items.retain(|p| !p.eq_ignore_ascii_case(item));
        self.sections.retain_items(|i| !i.eq_ignore_ascii_case(item));
    }

    /// Drop section entries of icons the Corral does not hold.
    pub fn prune_sections(&mut self) {
        let GroupContent::Items { items } = &self.content else { return };
        self.sections.retain_items(|n| items.iter().any(|i| i.eq_ignore_ascii_case(n)));
    }
}

impl Layout {
    /// The headings of a folder, whichever Folder Gates show it.
    pub fn folder_sections(&self, folder: &str) -> &Sections {
        if self.folder_sections.is_empty() { return &NONE; }
        self.folder_sections.get(&folder_key(folder)).unwrap_or(&NONE)
    }

    /// Change the headings of a folder. A folder left without any is not stored.
    pub fn edit_folder_sections<R>(&mut self, folder: &str, edit: impl FnOnce(&mut Sections) -> R) -> R {
        let key = folder_key(folder);
        let mut sections = self.folder_sections.remove(&key).unwrap_or_default();
        let out = edit(&mut sections);
        if !sections.is_empty() { self.folder_sections.insert(key, sections); }
        out
    }
}

/// Put `names` into `part` of Corral `id`. `order` is what that part shows now, `slot` the place in it: for a list the line between
/// two rows (moved rows still counted), for icons the cell the first one takes.
pub fn place(layout: &mut Layout, names: &[String], id: u64, part: usize, order: &[String], slot: usize, is_list: bool) {
    let Some(group) = layout.groups.iter_mut().find(|g| g.id == id) else { return };
    let GroupContent::Items { items } = &group.content else { return };
    let moving = |n: &str| names.iter().any(|m| m.eq_ignore_ascii_case(n));
    let passed = if is_list { order.iter().take(slot).filter(|n| moving(n)).count() } else { 0 };
    let rest: Vec<&String> = order.iter().filter(|n| !moving(n)).collect();
    let next = (slot - passed).min(rest.len());
    // unpinned icons stay behind the pinned ones of the part
    let pins = rest.iter().take_while(|n| group.is_pinned(n)).count();
    let stored: Vec<&String> = items.iter().filter(|n| !moving(n)).collect();
    let find = |name: &str| stored.iter().position(|i| i.eq_ignore_ascii_case(name));
    let at = match rest.get(next.max(pins)) {
        Some(n) => find(n),
        None => rest.last().and_then(|n| find(n)).map(|i| i + 1),
    }.unwrap_or(stored.len());
    let before = rest.get(next).filter(|_| next < pins).map(|n| n.to_string());
    let moved: Vec<String> = names.iter().filter(|n| group.is_pinned(n)).cloned().collect();
    if !moved.is_empty() {
        group.pinned_items.retain(|p| !moving(p));
        let to = before.and_then(|b| group.pinned_items.iter().position(|p| p.eq_ignore_ascii_case(&b))).unwrap_or(group.pinned_items.len());
        group.pinned_items.splice(to..to, moved);
    }
    for (k, name) in names.iter().enumerate() { layout.insert_item(name, id, at + k); }
    if let Some(group) = layout.groups.iter_mut().find(|g| g.id == id) { group.sections.set_part(names, part); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Rect;

    fn v(list: &[&str]) -> Vec<String> { list.iter().map(|s| s.to_string()).collect() }

    fn corral(items: &[&str], sections: &[&[&str]]) -> (Layout, u64) {
        let mut layout = Layout::new();
        let id = layout.add_group("A".into(), "m".into(), Rect::new(0, 0, 300, 300), GroupContent::Items { items: v(items) });
        for (n, s) in sections.iter().enumerate() { assert_eq!(layout.groups[0].sections.add(&format!("S{n}"), &v(s)), Some(n + 1)); }
        (layout, id)
    }

    /// What `part` shows: its icons in stored order, pinned ones first.
    fn shown(layout: &Layout, part: usize) -> Vec<String> {
        let g = &layout.groups[0];
        let GroupContent::Items { items } = &g.content else { panic!() };
        let mut out: Vec<String> = items.iter().filter(|n| g.sections.part_of(n) == part).cloned().collect();
        out.sort_by_key(|n| g.pinned_items.iter().position(|p| p == n).unwrap_or(usize::MAX));
        out
    }

    fn drop(layout: &mut Layout, names: &[&str], part: usize, slot: usize, is_list: bool) {
        let (id, order) = (layout.groups[0].id, shown(layout, part));
        place(layout, &v(names), id, part, &order, slot, is_list);
    }

    #[test]
    fn dropped_icons_land_where_they_were_dropped_in_every_part() {
        let (mut l, _) = corral(&["a", "b", "c", "d", "e"], &[&["d", "b"], &["e"]]);
        assert_eq!((shown(&l, 0), shown(&l, 1), shown(&l, 2)), (v(&["a", "c"]), v(&["b", "d"]), v(&["e"])));
        drop(&mut l, &["a"], 1, 1, false);
        assert_eq!(shown(&l, 1), v(&["b", "a", "d"]));
        drop(&mut l, &["b"], 1, 2, false); // icons: it takes the cell it was dropped on
        assert_eq!(shown(&l, 1), v(&["a", "d", "b"]));
        drop(&mut l, &["a"], 1, 2, true); // list: the line above the third row, itself counted
        assert_eq!(shown(&l, 1), v(&["d", "a", "b"]));
        drop(&mut l, &["d", "e"], 0, 0, false);
        assert_eq!((shown(&l, 0), shown(&l, 2)), (v(&["d", "e", "c"]), v(&[])));
        drop(&mut l, &["c"], 2, 0, false); // into an empty section
        drop(&mut l, &["new"], 2, 9, false); // from outside, past the end
        assert_eq!(shown(&l, 2), v(&["c", "new"]));
        let GroupContent::Items { items } = &l.groups[0].content else { panic!() };
        assert_eq!(items.len(), 6, "nothing lost or doubled: {items:?}");
    }

    #[test]
    fn pinned_icons_stay_first_in_their_section() {
        let (mut l, _) = corral(&["a", "b", "c", "d"], &[&["b", "c", "d"]]);
        l.groups[0].pinned_items = v(&["d", "c"]);
        assert_eq!(shown(&l, 1), v(&["d", "c", "b"]));
        drop(&mut l, &["a"], 1, 0, false);
        assert_eq!(shown(&l, 1), v(&["d", "c", "a", "b"]), "an unpinned icon goes behind them");
        drop(&mut l, &["c"], 1, 0, false);
        assert_eq!(shown(&l, 1), v(&["c", "d", "a", "b"]));
        drop(&mut l, &["d"], 0, 0, false);
        assert_eq!((shown(&l, 0), l.groups[0].is_pinned("d")), (v(&["d"]), true));
    }

    #[test]
    fn leaving_the_corral_leaves_the_section() {
        let (mut l, id) = corral(&["a", "b"], &[&["a", "b"]]);
        let other = l.add_group("B".into(), "m".into(), Rect::default(), GroupContent::Items { items: vec![] });
        l.insert_item("A", other, 0);
        l.assign_item("b", None);
        assert!(l.groups[0].sections[0].items.is_empty());
        l.assign_item("a", Some(id));
        assert_eq!(l.groups[0].sections.part_of("a"), 0, "an icon that comes back starts above the headings");
        l.groups[0].sections[0].items = v(&["gone", "A"]);
        l.groups[0].prune_sections();
        assert_eq!(l.groups[0].sections[0].items, v(&["A"]));
    }

    #[test]
    fn a_removed_heading_hands_its_icons_to_the_section_before() {
        let (mut l, _) = corral(&["a", "b", "c"], &[&["a"], &["b"]]);
        l.groups[0].sections.remove_heading(1);
        assert_eq!((shown(&l, 0), shown(&l, 1)), (v(&["c"]), v(&["a", "b"])));
        l.groups[0].sections.remove_heading(0);
        l.groups[0].sections.remove_heading(0);
        assert_eq!(shown(&l, 0), v(&["a", "b", "c"]));
    }

    #[test]
    fn titles_count_and_storage() {
        assert_eq!(clean_title("  Work  "), "Work");
        assert_eq!(clean_title(&"ż".repeat(90)).chars().count(), MAX_TITLE);
        let (mut l, _) = corral(&["a"], &[]);
        assert!(!serde_json::to_string(&l).unwrap().contains("sections"), "Corrals without sections are stored as before");
        for _ in 0..MAX { assert!(l.groups[0].sections.add("S", &[]).is_some()); }
        assert_eq!(l.groups[0].sections.add("S", &[]), None);
        l.groups[0].sections.set_part(&v(&["a"]), 3);
        let back: Layout = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(back.groups[0].sections, l.groups[0].sections);
    }

    #[test]
    fn a_folder_keeps_its_own_sections() {
        let mut l = Layout::new();
        assert!(!serde_json::to_string(&l).unwrap().contains("folder_sections"));
        assert!(l.folder_sections(r"C:\Games").is_empty());
        l.edit_folder_sections(r"C:\Games\", |s| s.add("Now", &v(&[r"C:\Games\a.txt"])));
        assert_eq!(l.folder_sections(r"c:\games").part_of(r"C:\Games\A.txt"), 1, "one entry, however the path is written");
        assert!(l.folder_sections(r"C:\Games\Old").is_empty(), "a folder inside it has its own");
        let back: Layout = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(back.folder_sections, l.folder_sections);
        l.edit_folder_sections(r"C:\Games", |s| s.remove_heading(0));
        assert!(l.folder_sections.is_empty(), "nothing is kept for a folder without headings");
    }

    #[test]
    fn a_renamed_file_stays_in_its_section() {
        let mut s = Sections::default();
        s.add("A", &v(&["a", "b"]));
        s.add("B", &v(&["c"]));
        assert!(s.rename_item("B", "B"), "only the case changed");
        assert!(s.rename_item("a", "d") && !s.rename_item("x", "y"));
        assert!(s.rename_item("c", "d"), "a name that is there twice stays once");
        assert_eq!((s.part_of("b"), s.part_of("d"), s[0].items.len()), (1, 2, 1));
    }
}
