//! Privacy mode in the app: the switch, its shortcut, and what has to close when it goes on (privacy-mode-spec).

use super::{App, log};
use crate::privacy;
use crate::range_names::shortcut_label;

impl App {
    /// `text` as it may be shown now.
    pub(super) fn private_text(&self, text: &str) -> String {
        if self.settings.privacy_mode { privacy::mask(text) } else { text.to_string() }
    }

    pub(super) fn toggle_privacy(&mut self) {
        if self.settings.disabled { return; }
        let on = !self.settings.privacy_mode;
        self.page_finish_motion(); // its pictures were taken before the switch
        self.persist_setting(|s| s.privacy_mode = on);
        self.privacy_changed();
        self.refresh_all();
    }

    /// After the setting changed, here or in Settings.
    pub(super) fn privacy_changed(&mut self) {
        let on = self.settings.privacy_mode;
        log(&format!("privacy mode: {}", if on { "on" } else { "off" }));
        if on {
            // open editors and previews show what the desktop now hides
            self.finish_note_edit(true);
            self.finish_naming(true);
            self.finish_rename(true);
            self.close_quick_look();
            self.close_find_overlay();
        }
        let text = match (on, self.privacy_shortcut()) {
            (true, Some(keys)) => format!("Privacy mode is on. {keys} turns it off."),
            (true, None) => "Privacy mode is on".into(),
            (false, _) => "Privacy mode is off".into(),
        };
        self.pill_say(&text);
    }

    /// True (and a word why) when Privacy mode keeps `what` closed.
    pub(super) fn privacy_refuses(&mut self, what: &str) -> bool {
        if !self.settings.privacy_mode { return false; }
        self.pill_say(&format!("Turn off Privacy mode to {what}"));
        true
    }

    /// The shortcut as text, when Windows gave it to Corral.
    pub(super) fn privacy_shortcut(&self) -> Option<String> {
        self.pages.privacy_key.filter(|k| k.held)
            .and_then(|k| privacy::shortcut(k.shortcut)).map(shortcut_label)
    }

    pub(super) fn privacy_menu_text(&self) -> windows::core::HSTRING {
        match self.privacy_shortcut() {
            Some(keys) => format!("Privacy mode\t{}", keys.replace(" + ", "+")).into(),
            None => "Privacy mode".into(),
        }
    }
}
