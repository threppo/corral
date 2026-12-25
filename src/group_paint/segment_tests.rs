use super::*;

fn member(dpi: u32, gate: bool) -> SegmentInput {
    SegmentInput { want: ButtonSet { menu: true, up: gate, close: true }, folder: gate, text_w: px(300.0, dpi) }
}

fn segmented_items(strip: Rect, dpi: u32, count: usize) -> Vec<TabItem> {
    let layout = tab_segments(strip, dpi, TABS_ROUNDED, &vec![member(dpi, false); count]).unwrap();
    layout.into_iter().enumerate().map(|(i, s)| TabItem {
        title: format!("Member {i}"), hit: s.hit, active: i == 0, hovered: false, own_color: None,
        custom_text: None, weight: 400 + i as u16 * 100, italic: i == 1,
        segment: Some(SegmentChrome { layout: s.layout, hover: 0.0, buttons: 0.0,
            menu: ButtonState::Rest, up: ButtonState::Disabled, close: ButtonState::Rest }),
    }).collect()
}

#[test]
fn segments_share_full_width_and_preserve_buttons_and_title_at_all_dpis() {
    for dpi in DPIS {
        for count in [2, 3, 5] {
            let strip = rect(-px(35.0, dpi), px(19.0, dpi), px(180.0 * count as f64 - 35.0, dpi) + 1, px(43.0, dpi));
            let members: Vec<_> = (0..count).map(|i| member(dpi, i % 2 != 0)).collect();
            let segments = tab_segments(strip, dpi, TABS_ROUNDED, &members).unwrap();
            assert_eq!(segments.len(), count);
            assert_eq!(segments.first().unwrap().hit.left, strip.left);
            assert_eq!(segments.last().unwrap().hit.right, strip.right);
            let widths: Vec<_> = segments.iter().map(|s| s.hit.width()).collect();
            assert!(widths.iter().max().unwrap() - widths.iter().min().unwrap() <= 1);
            for pair in segments.windows(2) { assert_eq!(pair[1].hit.left - pair[0].hit.right, px(4.0, dpi)); }
            for (s, m) in segments.iter().zip(&members) {
                let l = s.layout;
                assert_eq!(s.hit.height(), strip.height());
                assert_eq!(l.menu.unwrap().right, l.close.unwrap().left);
                assert_eq!(l.close.unwrap().right, s.hit.right - px(CLUSTER_PAD, dpi));
                assert_eq!(l.up.is_some(), m.want.up);
                let reserved = if m.folder { px(GLYPH, dpi) + px(TEXT_GAP, dpi) } else { 0 };
                assert!(l.span.1 - l.span.0 - reserved >= px(48.0, dpi));
                let mut parts: Vec<_> = [l.menu, l.up, l.close, l.folder, l.text].into_iter().flatten().collect();
                parts.sort_by_key(|r| r.left);
                for pair in parts.windows(2) { assert!(pair[0].right <= pair[1].left); }
            }
        }
    }
}

#[test]
fn narrow_segments_drop_close_then_up_then_menu_before_the_pill_path() {
    for dpi in DPIS {
        for count in [2, 3, 5] {
            for gate in [false, true] {
                let m = member(dpi, gate);
                let folder = if gate { px(GLYPH, dpi) + px(TEXT_GAP, dpi) } else { 0 };
                let total = |seg: i32| seg * count as i32 + px(4.0, dpi) * (count as i32 - 1);
                let at = |seg: i32| tab_segments(rect(0, 0, total(seg), metrics(dpi).title_h), dpi, TABS_ROUNDED, &vec![m; count]);
                let kept = |seg: i32| at(seg).unwrap().iter()
                    .map(|s| (s.layout.menu.is_some(), s.layout.up.is_some(), s.layout.close.is_some())).collect::<Vec<_>>();
                let (side, edge) = (px(CLUSTER_PAD, dpi) + px(TEXT_GAP, dpi), px(EDGE_PAD, dpi));
                let lead = if gate { side + px(BTN_W, dpi) } else { edge };
                let full = lead + side + 2 * px(BTN_W, dpi) + px(48.0, dpi) + folder;
                assert!(kept(full).iter().all(|k| *k == (true, gate, true)));
                assert!(kept(full - 1).iter().all(|k| *k == (true, gate, false)), "close goes first");
                // Both sides of every step: the narrowest tab that keeps the menu, with and without Up.
                let menu_min = |lead: i32| lead + side + px(BTN_W, dpi) + px(48.0, dpi) + folder;
                assert!(kept(menu_min(lead)).iter().all(|k| *k == (true, gate, false)));
                if gate {
                    assert!(kept(menu_min(lead) - 1).iter().all(|k| *k == (true, false, false)), "then Up");
                    assert!(kept(menu_min(edge)).iter().all(|k| *k == (true, false, false)));
                }
                assert!(kept(menu_min(edge) - 1).iter().all(|k| *k == (false, false, false)), "then the menu");
                let bare = 2 * px(EDGE_PAD, dpi) + px(48.0, dpi) + folder;
                assert!(kept(bare).iter().all(|k| *k == (false, false, false)), "then the menu");
                let width = total(bare);
                assert!(at(bare - 1).is_none());
                let narrow = rect(0, 0, width - 1, metrics(dpi).title_h);
                assert!(tab_segments(narrow, dpi, TABS_ROUNDED, &vec![m; count]).is_none());
                assert!(!crate::tabs::tab_cells(narrow, (px(32.0, dpi), width - px(32.0, dpi)),
                    count, 0, TABS_ROUNDED, dpi).is_empty());
            }
        }
    }
    assert!(tab_segments(rect(0, 0, 800, 24), 96, TABS_ROUNDED, &[member(96, false)]).is_none());
    assert!(tab_segments(rect(0, 0, 800, 0), 96, TABS_ROUNDED, &[member(96, false); 2]).is_none());
}

#[test]
fn segment_hit_tests_route_every_button_and_never_hit_the_gaps() {
    for dpi in DPIS {
        for count in [2, 3, 5] {
            let strip = rect(17, 23, 17 + px(180.0 * count as f64, dpi), 23 + metrics(dpi).title_h);
            let segments = tab_segments(strip, dpi, TABS_ROUNDED, &vec![member(dpi, true); count]).unwrap();
            for s in &segments {
                let centre = |r: Rect| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
                for (r, part) in [(s.layout.menu.unwrap(), SegmentPart::Menu), (s.layout.close.unwrap(), SegmentPart::Close), (s.layout.up.unwrap(), SegmentPart::Up)] {
                    assert_eq!(s.hit_test(centre(r), true, true), Some(part));
                    assert_eq!(segments.iter().filter(|s| s.hit_test(centre(r), true, true).is_some()).count(), 1);
                }
                assert_eq!(s.hit_test(centre(s.layout.text.unwrap()), true, true), Some(SegmentPart::Title));
                assert_eq!(s.hit_test(centre(s.layout.up.unwrap()), true, false), Some(SegmentPart::Title));
                assert_eq!(s.hit_test(centre(s.layout.menu.unwrap()), false, true), Some(SegmentPart::Title));
                assert_eq!(s.hit_test(centre(s.layout.close.unwrap()), false, true), Some(SegmentPart::Title));
            }
            for pair in segments.windows(2) {
                let gap = (pair[0].hit.right, strip.top + strip.height() / 2);
                assert!(segments.iter().all(|s| s.hit_test(gap, true, true).is_none()));
            }
        }
    }
}

#[test]
fn a_set_is_one_pane_with_its_tabs_inside_the_strip() {
    for dpi in DPIS {
        for style in [TABS_FLAT, TABS_SEGMENTED, TABS_ROUNDED] {
            for square in [false, true] {
                for folded in [false, true] {
                    for above in [true, false] {
                        let height = px(160.0, dpi);
                        let h = metrics(dpi).title_h;
                        let strip = if above || folded { rect(0, 0, px(540.0, dpi), h) } else { rect(0, height - h, px(540.0, dpi), height) };
                        let tabs = segmented_items(strip, dpi, 3);
                        let mut p = inputs(dpi, "", Some(TabsPaint { style, tabs: &tabs }));
                        p.outer = if folded { strip } else { rect(0, 0, strip.right, height) };
                        p.strip = Some(strip);
                        p.strip_above = above;
                        (p.square_edges, p.folded) = (square, folded);
                        let mut rec = Rec::default();
                        paint_fills(&mut rec, &p).unwrap();
                        let radius = p.radius();
                        assert_eq!(radius == 0.0, square);
                        assert!(matches!(rec.0[0], Op::Shape(r, radii, _) if r == rectf(p.outer) && radii == [radius; 4]), "one pane: {:?}", rec.0);
                        for op in &rec.0[1..] {
                            let (r, radii) = match op { Op::Shape(r, radii, _) => (*r, *radii), Op::Round(r, radius, _) => (*r, [*radius; 4]), op => panic!("{op:?}") };
                            assert!(r.left >= strip.left as f32 && r.right <= strip.right as f32 && r.top >= strip.top as f32 && r.bottom <= strip.bottom as f32);
                            // A fill that reaches a corner of the pane is as round as the pane there.
                            for (i, (x, y)) in [(r.left, r.top), (r.right, r.top), (r.right, r.bottom), (r.left, r.bottom)].into_iter().enumerate() {
                                let corner = (x == p.outer.left as f32 || x == p.outer.right as f32) && (y == p.outer.top as f32 || y == p.outer.bottom as f32);
                                assert!(!corner || radii[i] == radius, "corner {i} of {op:?}");
                            }
                        }
                        let mut mask = Rec::default();
                        paint_mask(&mut mask, &p).unwrap();
                        assert!(matches!(mask.0[..], [Op::Shape(r, radii, c)] if r == rectf(p.outer) && radii == [radius; 4] && c.a == 255));
                        let shape = finish_shape(&p);
                        assert_eq!((shape.rect, shape.radii, shape.folded, shape.title_below), (p.outer, [radius; 4], folded, !above));
                    }
                }
            }
        }
    }
}

#[test]
fn a_tab_lights_up_with_the_pointer_and_hides_with_the_title() {
    let strip = rect(0, 0, 600, 26);
    let mut tabs = segmented_items(strip, 96, 3);
    let fills = |tabs: &[TabItem], reveal: f64| {
        let mut p = inputs(96, "", Some(TabsPaint { style: TABS_ROUNDED, tabs }));
        p.outer.right = strip.right;
        p.strip = Some(strip);
        p.reveal = reveal;
        p.strip_hover = 1.0;
        let mut rec = Rec::default();
        paint_fills(&mut rec, &p).unwrap();
        rec.0.iter().skip(1).map(|o| if let Op::Shape(_, _, c) = o { c.a } else { panic!("{o:?}") }).collect::<Vec<_>>()
    };
    assert_eq!(fills(&tabs, 1.0), [pct_alpha(17)], "only the open tab, no wash over the whole strip");
    tabs[1].segment.as_mut().unwrap().hover = 0.5;
    let half = fills(&tabs, 1.0)[1];
    tabs[1].segment.as_mut().unwrap().hover = 1.0;
    assert!(half > 0 && half < fills(&tabs, 1.0)[1], "it fades in");
    assert!(fills(&tabs, 0.0).is_empty());
}

#[test]
fn segment_chrome_preserves_member_fonts_text_alpha_buttons_and_high_contrast() {
    let strip = rect(0, 0, 500, 24);
    let mut tabs = segmented_items(strip, 96, 2);
    tabs[1].segment.as_mut().unwrap().buttons = 1.0;
    tabs[1].segment.as_mut().unwrap().menu = ButtonState::Pressed;
    let mut p = inputs(96, "", Some(TabsPaint { style: TABS_ROUNDED, tabs: &tabs }));
    p.strip = Some(strip);
    p.outer.right = strip.right;
    let mut rec = Rec::default();
    paint_chrome(&mut rec, &p).unwrap();
    let text: Vec<_> = rec.0.iter().filter_map(|o| if let Op::Text(_, _, c) = o { Some(c.a) } else { None }).collect();
    assert_eq!(text, [255, pct_alpha(70)]);
    assert_eq!((rec.1[0].weight, rec.1[1].weight, rec.1[1].italic), (400, 500, true));
    assert_eq!(rec.0.iter().filter(|o| matches!(o, Op::Glyph(Glyph::Menu, ..))).count(), 1);
    assert_eq!(rec.0.iter().filter(|o| matches!(o, Op::Glyph(Glyph::Close, ..))).count(), 1);
    let hc = HighContrast { window: [1,2,3], window_text: [4,5,6], highlight: [7,8,9], highlight_text: [10,11,12] };
    p.high_contrast = Some(hc);
    let mut rec = Rec::default();
    paint_fills(&mut rec, &p).unwrap();
    assert_eq!(rec.0.len(), 2, "the pane and the open tab");
    assert!(matches!(rec.0[1], Op::Shape(_, _, c) if c == rgba(hc.highlight,255)));
    paint_chrome(&mut rec, &p).unwrap();
    assert!(rec.0.iter().filter_map(|o| if let Op::Text(_,_,c) = o { Some(c) } else { None }).all(|c| c.a == 255));
}

#[test]
fn the_menu_only_arrow_follows_the_title_and_points_to_the_list() {
    for dpi in DPIS {
        let strip = rect(0, 0, px(300.0, dpi), metrics(dpi).title_h);
        let room = tab_list_room(dpi);
        let text_w = px(80.0, dpi);
        let base = layout_title(&TitleLayoutInput { strip, dpi, want: ButtonSet { menu: true, up: false, close: true }, folder: false, text_w: text_w + room });
        let layout = with_tab_list(base, dpi);
        let (text, arrow) = (layout.text.unwrap(), layout.tab_list.unwrap());
        assert_eq!(text.width(), text_w, "the title keeps its measured width");
        assert_eq!(arrow.left - text.right, room - px(GLYPH, dpi), "a gap between them");
        assert_eq!(arrow.right, base.text.unwrap().right);
        let narrow = TitleLayout { text: Some(rect(0, 0, room - 1, 10)), ..Default::default() };
        assert_eq!(with_tab_list(narrow, dpi), narrow, "no room: only the text");
        let unnamed = TitleLayout { text: Some(rect(0, 0, room, 10)), ..Default::default() };
        assert!(with_tab_list(unnamed, dpi).tab_list.is_some(), "an empty title still gets the arrow");
    }
    let strip = rect(0, 0, 300, 24);
    let layout = with_tab_list(layout_title(&TitleLayoutInput { strip, dpi: 96, want: ButtonSet { menu: true, up: false, close: true }, folder: false, text_w: 100 }), 96);
    for (above, want) in [(true, Glyph::Expand), (false, Glyph::Collapse)] {
        let mut p = inputs(96, "Docs", None);
        p.strip = Some(strip);
        p.strip_above = above;
        p.layout = layout;
        assert!(record(&p).iter().any(|op| matches!(op, Op::Glyph(g, ..) if *g == want)), "{want:?}");
    }
}

#[test]
fn one_outline_goes_around_the_whole_corral_in_every_style() {
    for style in [TABS_FLAT, TABS_SEGMENTED, TABS_ROUNDED] {
        let strip = rect(0, 0, 540, 26);
        let tabs = segmented_items(strip, 96, 2);
        let mut p = inputs(96, "", Some(TabsPaint { style, tabs: &tabs }));
        p.outer = rect(0, 0, 540, 160);
        p.strip = Some(strip);
        p.outline = true;
        let rings: Vec<_> = record(&p).iter().filter_map(|o| if let Op::Ring(r, ..) = o { Some(*r) } else { None }).collect();
        assert_eq!(rings, [rectf(p.outer)]);
    }
}
