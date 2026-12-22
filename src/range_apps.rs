//! Which Range to show when apps start and close (named-ranges-spec 5). Pure logic: `app/range_apps.rs` tells it
//! which app came to the front and which one closed, and does the switching.

/// A closed app may be restarting: Corral waits this long before it goes back.
pub const GRACE_MS: u64 = 3000;

#[derive(Debug)]
struct Run {
    exe: String,
    /// The Range it switched to; `None` once the user switched by hand, until the app is closed.
    range: Option<i32>,
    closed_at: Option<u64>,
}

/// Apps that switched the Range and still run, the newest last.
#[derive(Debug, Default)]
pub struct Machine {
    runs: Vec<Run>,
    /// The Range to go back to when the last of them closes.
    home: Option<i32>,
}

impl Machine {
    /// `exe` is in front and belongs to `range`. Returns the Range to show when this is its first time since it
    /// started; `current` is where the desktop is now.
    pub fn front(&mut self, exe: &str, range: Option<i32>, current: i32) -> Option<i32> {
        if let Some(run) = self.runs.iter_mut().find(|r| r.exe == exe) {
            run.closed_at = None;
            return None;
        }
        let range = range?;
        if self.runs.iter().all(|r| r.range.is_none()) { self.home = Some(current); }
        self.runs.push(Run { exe: exe.into(), range: Some(range), closed_at: None });
        Some(range)
    }

    /// The last process of `exe` ended.
    pub fn closed(&mut self, exe: &str, now: u64) {
        if let Some(run) = self.runs.iter_mut().find(|r| r.exe == exe) { run.closed_at = Some(now); }
    }

    /// Forget apps that stayed closed. Returns the Range to show when the newest one was among them: that of the
    /// newest app still running, else where it all began.
    pub fn tick(&mut self, now: u64) -> Option<i32> {
        let gone = |r: &Run| r.closed_at.is_some_and(|t| now.saturating_sub(t) >= GRACE_MS);
        let newest_gone = self.runs.iter().rfind(|r| r.range.is_some()).is_some_and(gone);
        self.runs.retain(|r| !gone(r));
        if !newest_gone { return None; }
        self.runs.iter().rev().find_map(|r| r.range).or_else(|| self.home.take())
    }

    /// The user switched by hand, or the layout was replaced: nothing goes back, and the apps running now do not
    /// switch again.
    pub fn forget(&mut self) {
        self.home = None;
        for run in &mut self.runs { run.range = None; }
    }

    /// The Ranges in `removed` were deleted and the ones above them moved down.
    pub fn renumber(&mut self, removed: &[i32]) {
        for range in self.runs.iter_mut().map(|r| &mut r.range).chain([&mut self.home]) {
            *range = range.filter(|n| !removed.contains(n)).map(|n| crate::pages::renumber(n, removed));
        }
    }

    /// An app that switched is still known, running or closed a moment ago.
    pub fn is_idle(&self) -> bool {
        self.runs.is_empty()
    }

    pub fn is_running(&self, exe: &str) -> bool {
        self.runs.iter().any(|r| r.exe == exe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back_after_the_wait() {
        let mut m = Machine::default();
        assert_eq!(m.front("game.exe", Some(2), 0), Some(2));
        assert_eq!(m.front("game.exe", Some(2), 2), None, "coming to the front again does nothing");
        assert_eq!(m.front("other.exe", None, 2), None, "not a listed app");
        m.closed("game.exe", 1000);
        assert_eq!(m.tick(1000 + GRACE_MS - 1), None);
        assert_eq!(m.tick(1000 + GRACE_MS), Some(0));
        assert_eq!(m.tick(9000), None);
        assert!(m.is_idle());
        assert_eq!(m.front("game.exe", Some(2), 1), Some(2), "started again");
        m.closed("game.exe", 10_000);
        assert_eq!(m.tick(20_000), Some(1));
    }

    #[test]
    fn a_restart_within_the_wait_stays() {
        let mut m = Machine::default();
        m.front("game.exe", Some(1), 0);
        m.closed("game.exe", 0);
        assert_eq!(m.front("game.exe", Some(1), 1), None);
        assert_eq!(m.tick(60_000), None);
        assert!(m.is_running("game.exe"));
    }

    #[test]
    fn a_manual_switch_forgets_the_way_back_until_the_app_is_opened_again() {
        let mut m = Machine::default();
        m.front("game.exe", Some(1), 0);
        m.forget();
        assert_eq!(m.front("game.exe", Some(1), 2), None);
        m.closed("game.exe", 0);
        assert_eq!(m.tick(5000), None);
        assert_eq!(m.front("game.exe", Some(1), 2), Some(1));
    }

    #[test]
    fn the_newest_app_wins_in_either_closing_order() {
        for (first, then) in [("a.exe", [None, Some(0)]), ("b.exe", [Some(1), Some(0)])] {
            let mut m = Machine::default();
            assert_eq!(m.front("a.exe", Some(1), 0), Some(1));
            assert_eq!(m.front("b.exe", Some(2), 1), Some(2));
            let second = if first == "a.exe" { "b.exe" } else { "a.exe" };
            m.closed(first, 0);
            assert_eq!(m.tick(3000), then[0]);
            m.closed(second, 4000);
            assert_eq!(m.tick(7000), then[1]);
        }
        let mut m = Machine::default();
        m.front("a.exe", Some(1), 0);
        m.front("b.exe", Some(2), 1);
        m.closed("a.exe", 0);
        m.closed("b.exe", 0);
        assert_eq!(m.tick(3000), Some(0), "both closed together");
    }

    #[test]
    fn an_app_opened_after_a_manual_switch_goes_back_to_where_the_user_was() {
        let mut m = Machine::default();
        m.front("a.exe", Some(1), 0);
        m.forget(); // to Range 3
        assert_eq!(m.front("b.exe", Some(2), 3), Some(2));
        m.closed("b.exe", 0);
        assert_eq!(m.tick(3000), Some(3), "not the Range of the app the user moved away from");
    }

    #[test]
    fn deleted_ranges_are_followed() {
        let mut m = Machine::default();
        m.front("a.exe", Some(3), 2);
        m.renumber(&[1]);
        m.closed("a.exe", 0);
        assert_eq!(m.tick(3000), Some(1));
        let mut m = Machine::default();
        m.front("a.exe", Some(3), 1);
        m.renumber(&[1]);
        m.closed("a.exe", 0);
        assert_eq!(m.tick(3000), None, "the way back is gone");
    }
}
