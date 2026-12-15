//! Frozen v0.1 and v0.2 layout and settings compatibility regression tests.
//!
//! Ensures every released Corral format continues to load cleanly and round-trip without
//! data loss as new optional fields (such as Smart Gate filters) are added.

use crate::model::{GroupContent, Layout, RollState};
use crate::settings::{self, Settings};

#[test]
fn v0_1_layout_loads_drops_legacy_scroll_and_preserves_groups_and_views() {
    let raw = include_str!("../tests/fixtures/v0.1-layout.json");
    let layout: Layout = serde_json::from_str(raw).expect("v0.1 layout must deserialize");
    assert_eq!(layout.groups.len(), 2);
    assert_eq!(layout.groups[0].title, "Work");
    assert_eq!(layout.groups[0].scroll, 0, "legacy stored scroll is ignored on load");
    assert!(layout.groups[0].gate_filter.is_none());
    assert!(matches!(layout.groups[1].content, GroupContent::Portal { .. }));
    assert!(layout.groups[1].hide_link_overlays);
    assert_eq!(layout.loose.len(), 1);
    assert!(layout.view_states.contains_key(r"C:\Users\Sample\Downloads"));

    let reserialized = serde_json::to_string(&layout).unwrap();
    assert!(!reserialized.contains("\"scroll\""), "legacy scroll key must not be written back");
    assert!(!reserialized.contains("\"gate_filter\""), "absent gate_filter must be omitted");
    let roundtrip: Layout = serde_json::from_str(&reserialized).unwrap();
    assert_eq!(roundtrip, layout);
}

#[test]
fn v0_2_layout_preserves_tabs_zoom_columns_rescued_home_and_unknown_future_keys() {
    let raw = include_str!("../tests/fixtures/v0.2-layout.json");
    let layout: Layout = serde_json::from_str(raw).expect("v0.2 layout must deserialize");
    assert_eq!(layout.groups.len(), 2);
    let g0 = &layout.groups[0];
    assert!(g0.tab.is_some());
    assert!(g0.dock_top);
    assert_eq!(g0.roll, RollState::Docked);
    assert_eq!(g0.icon_zoom, Some(150));
    assert_eq!(g0.view(), crate::view_state::View::Details);
    assert!(g0.extra.contains_key("future_field"));
    let g1 = &layout.groups[1];
    assert_eq!(g1.rescued_home.as_ref().unwrap().monitor, r"\\.\DISPLAY2");

    let saved = serde_json::to_string(&layout).unwrap();
    let roundtrip: Layout = serde_json::from_str(&saved).unwrap();
    assert_eq!(roundtrip, layout);
    assert_eq!(roundtrip.groups[0].extra.get("future_field"), g0.extra.get("future_field"));
}

#[test]
fn v0_1_and_v0_2_settings_load_cleanly_and_drop_retired_keys() {
    let v1_raw = include_str!("../tests/fixtures/v0.1-settings.json");
    let v1: Settings = settings::round_up_store::decode(v1_raw).expect("v0.1 settings must decode");
    assert_eq!(v1.tabs_style, 1);
    assert_eq!(v1.snap_padding, 8);
    let v1_saved = settings::round_up_store::encode(&v1).unwrap();
    assert!(!v1_saved.contains("UseTitlebarControlsOnAllTabs"));
    assert!(!v1_saved.contains("TabsDimNonSelectedTabOnMouseover"));

    let v2_raw = include_str!("../tests/fixtures/v0.2-settings.json");
    let v2: Settings = settings::round_up_store::decode(v2_raw).expect("v0.2 settings must decode");
    assert_eq!(v2.tabs_style, 3);
    assert!(!v2.tabs_require_confirmation);
    assert_eq!(v2.snap_padding, 6);
    assert!(v2.title_edge_auto_adjust);
    assert!(v2.desktop_blend_corral_backgrounds);
    let v2_saved = settings::round_up_store::encode(&v2).unwrap();
    let v2_back: Settings = settings::round_up_store::decode(&v2_saved).unwrap();
    // Pre-round_up settings trigger a one-time migration on first load; once saved, re-loading is idempotent.
    assert!(v2.round_up.migration_pending);
    assert!(!v2_back.round_up.migration_pending);
    let mut expected = v2;
    expected.round_up.migration_pending = false;
    assert_eq!(v2_back, expected);
    let v2_saved2 = settings::round_up_store::encode(&v2_back).unwrap();
    let v2_back2: Settings = settings::round_up_store::decode(&v2_saved2).unwrap();
    assert_eq!(v2_back2, v2_back);
}
