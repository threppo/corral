//! In-memory layout undo/redo ring buffer (`Ctrl+Z` / `Ctrl+Y`).
//!
//! Only Corral layout state (groups, positions, tabs, desktop item references, Gate filters) is
//! stored and restored. Undo and redo never move, rename, or delete files on disk.

use crate::model::Layout;

const DEFAULT_CAPACITY: usize = 30;

#[derive(Clone, Debug)]
struct Entry {
    label: &'static str,
    layout: Layout,
}

#[derive(Debug)]
pub struct UndoStack {
    past: Vec<Entry>,
    future: Vec<Entry>,
    capacity: usize,
}

impl Default for UndoStack {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY)
    }
}

impl UndoStack {
    pub fn new(capacity: usize) -> Self {
        Self { past: Vec::new(), future: Vec::new(), capacity: capacity.max(1) }
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Push `before` onto the undo history when it actually differs from `after`.
    /// Clears the redo branch and caps history to `capacity`.
    pub fn record(&mut self, label: &'static str, before: Layout, after: &Layout) -> bool {
        if &before == after {
            return false;
        }
        self.push_before(label, before);
        true
    }

    /// Push a pre-mutation snapshot directly (caller is about to mutate the layout).
    pub fn push_before(&mut self, label: &'static str, before: Layout) {
        if self.past.last().is_some_and(|e| e.layout == before) {
            return;
        }
        self.future.clear();
        if self.past.len() >= self.capacity {
            self.past.remove(0);
        }
        self.past.push(Entry { label, layout: before });
    }

    /// Pop the most recent layout snapshot and push `current` onto the redo stack.
    pub fn undo(&mut self, current: Layout) -> Option<(&'static str, Layout)> {
        let entry = self.past.pop()?;
        if self.future.len() >= self.capacity {
            self.future.remove(0);
        }
        self.future.push(Entry { label: entry.label, layout: current });
        Some((entry.label, entry.layout))
    }

    /// Re-apply the most recently undone layout snapshot and push `current` back onto undo.
    pub fn redo(&mut self, current: Layout) -> Option<(&'static str, Layout)> {
        let entry = self.future.pop()?;
        if self.past.len() >= self.capacity {
            self.past.remove(0);
        }
        self.past.push(Entry { label: entry.label, layout: current });
        Some((entry.label, entry.layout))
    }

    pub fn clear(&mut self) {
        self.past.clear();
        self.future.clear();
    }
}

/// Build the layout to install for an undo/redo step: the arrangement comes from `restored`, while
/// bookkeeping that is not an arrangement stays as it is live. Desk setups (saved bank and runtime
/// monitor state), profiles, the lock, Round-up's seen set and the id allocators are never rolled
/// back: undoing a move must not forget a learned monitor setup, reuse a dissolved id, or make
/// Round-up treat already-sorted icons as new.
pub fn merge_restored(live: &Layout, mut restored: Layout) -> Layout {
    restored.version = live.version;
    restored.next_id = live.next_id.max(restored.next_id);
    restored.last_tab_set_id = live.last_tab_set_id.max(restored.last_tab_set_id);
    restored.desktop_locked = live.desktop_locked;
    restored.seen = live.seen.clone();
    restored.seen_initialized = live.seen_initialized;
    restored.round_up_initialized = live.round_up_initialized;
    restored.desk_setups = live.desk_setups.clone();
    restored.profiles = live.profiles.clone();
    restored.active_profile = live.active_profile.clone();
    restored.quiet_suggestions = live.quiet_suggestions.clone();
    restored
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Rect;
    use crate::model::GroupContent;

    fn layout_titled(title: &str) -> Layout {
        let mut l = Layout::new();
        l.add_group(title.into(), "DISPLAY1".into(), Rect::new(10, 20, 310, 220), GroupContent::Items { items: vec![] });
        l
    }

    #[test]
    fn undo_and_redo_roundtrip_and_branching_clears_redo() {
        let mut stack = UndoStack::new(10);
        let a = layout_titled("A");
        let b = layout_titled("B");
        let c = layout_titled("C");

        assert!(!stack.record("noop", a.clone(), &a));
        assert!(stack.record("rename to B", a.clone(), &b));
        assert!(stack.record("rename to C", b.clone(), &c));

        let (label, restored) = stack.undo(c.clone()).unwrap();
        assert_eq!(label, "rename to C");
        assert_eq!(restored, b);

        let (label, restored2) = stack.undo(b.clone()).unwrap();
        assert_eq!(label, "rename to B");
        assert_eq!(restored2, a);
        assert!(stack.undo(a.clone()).is_none());

        let (label, redone) = stack.redo(a.clone()).unwrap();
        assert_eq!(label, "rename to B");
        assert_eq!(redone, b);

        // Recording a new branch clears the old redo entry ("C").
        let d = layout_titled("D");
        assert!(stack.record("rename to D", b.clone(), &d));
        assert!(stack.redo(d.clone()).is_none());
    }

    #[test]
    fn merge_keeps_live_bookkeeping_and_takes_the_restored_arrangement() {
        let old = layout_titled("Old");
        let mut live = old.clone();
        live.groups[0].title = "New".into();
        live.add_group("Later".into(), "DISPLAY1".into(), Rect::new(0, 0, 100, 100), GroupContent::Items { items: vec![] });
        live.seen.insert("c:\\desktop\\a.txt".into());
        live.last_tab_set_id = 42;
        live.active_profile = "dock".into();
        live.profiles = serde_json::json!({"dock": {}});

        let merged = merge_restored(&live, old.clone());
        assert_eq!(merged.groups, old.groups, "arrangement is the undone one");
        assert_eq!(merged.next_id, live.next_id, "ids are never handed out twice");
        assert_eq!(merged.last_tab_set_id, 42);
        assert!(merged.seen.contains("c:\\desktop\\a.txt"), "Round-up does not see sorted icons as new again");
        assert_eq!(merged.active_profile, "dock");
        assert_eq!(merged.profiles, live.profiles);
        assert_eq!(merged.desk_setups, live.desk_setups);
    }

    #[test]
    fn range_names_are_undone_in_step_with_the_numbers_they_belong_to() {
        use crate::range_names::{renumber, set_name};
        let mut stack = UndoStack::new(10);
        let mut live = layout_titled("Launchers");
        live.groups[0].swipe_index = 2;
        set_name(&mut live.ranges, 2, "Gaming").unwrap();
        let start = live.clone();

        // Move the Corral away, then the emptied Range 1 goes and Gaming becomes Range 1, then rename it.
        stack.push_before("Move to Range", live.clone());
        live.groups[0].swipe_index = 0;
        renumber(&mut live.ranges, &[1]);
        stack.push_before("Edit Range", live.clone());
        let moved = live.clone();
        set_name(&mut live.ranges, 1, "Games").unwrap();
        let renamed = live.clone();

        let (_, step) = stack.undo(live.clone()).unwrap();
        live = merge_restored(&live, step);
        assert_eq!((live.range_name(1), live.groups[0].swipe_index), (Some("Gaming"), 0), "the name goes back first");
        assert_eq!(live, moved);
        let (_, step) = stack.undo(live.clone()).unwrap();
        live = merge_restored(&live, step);
        assert_eq!((live.range_name(2), live.range_name(1), live.groups[0].swipe_index), (Some("Gaming"), None, 2));
        assert_eq!(live, start);
        for _ in 0..2 {
            let (_, step) = stack.redo(live.clone()).unwrap();
            live = merge_restored(&live, step);
        }
        assert_eq!(live, renamed);
    }

    #[test]
    fn capacity_caps_history_without_losing_newest_steps() {
        let mut stack = UndoStack::new(3);
        let layouts: Vec<Layout> = (0..6).map(|i| layout_titled(&format!("G{i}"))).collect();
        for i in 0..5 {
            assert!(stack.record("step", layouts[i].clone(), &layouts[i + 1]));
        }
        let mut cur = layouts[5].clone();
        let mut undone = Vec::new();
        while let Some((_, prev)) = stack.undo(cur) {
            undone.push(prev.groups[0].title.clone());
            cur = prev;
        }
        assert_eq!(undone, vec!["G4", "G3", "G2"]);
    }
}
