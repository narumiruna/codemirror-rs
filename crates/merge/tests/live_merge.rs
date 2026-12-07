use std::{ops::Range, sync::Arc};

use codemirror_merge::*;
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, Text, TextInput, TransactionChanges,
    TransactionSpec,
};
use serde_json::{Value, json};

#[path = "live_merge/controls.rs"]
mod controls;
#[path = "fixtures/frame_copy.rs"]
mod frame_copy;
#[path = "fixtures/paired_control.rs"]
mod paired_control;
#[path = "live_merge/paired_filters.rs"]
mod paired_filters;
#[path = "live_merge/policies.rs"]
mod policies;
#[path = "live_merge/publication.rs"]
mod publication;
#[path = "live_merge/routed.rs"]
mod routed;
#[path = "live_merge/split.rs"]
mod split;
#[path = "live_merge/stock.rs"]
mod stock_api;
#[path = "live_merge/virtual_rows.rs"]
mod virtual_rows;

#[cfg(windows)]
#[path = "live_merge/wpf.rs"]
mod wpf;

fn text(s: &str) -> Text {
    Text::from_units(&s.encode_utf16().collect::<Vec<_>>()).unwrap()
}
fn state(doc: Text) -> EditorState {
    EditorState::new(doc, EditorSelection::single(0, 0)).unwrap()
}
fn fixture(name: &str) -> Vec<&'static str> {
    include_str!("fixtures/live_merge.tsv")
        .lines()
        .find_map(|s| {
            let mut columns = s.split('\t');
            (columns.next() == Some(name)).then(|| columns.collect())
        })
        .unwrap()
}
fn edit(doc: &Text, range: Range<usize>, insert: &str) -> ChangeSet {
    ChangeSet::of(doc.len(), [Change::new(range, text(insert))]).unwrap()
}
fn unified(original: &str, draft: &str, config: Utf16UnifiedMergeConfig) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(&text(draft)),
        EditorSelection::single(0, 0),
        codemirror_merge::stock::unified_merge_view(text(original), config),
    )
    .unwrap()
}
fn update_original(state: &EditorState, range: Range<usize>, insert: &str) -> EditorState {
    let merge = unified_merge_state_utf16(state).unwrap().unwrap();
    let changes = edit(merge.original(), range, insert);
    let effect = original_doc_change_effect_utf16(state, changes).unwrap();
    state
        .prepare_transaction(&[TransactionSpec {
            effects: &[effect],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state
}

#[test]
fn nullable_context_and_installed_unified_options() {
    let doc = text("same");
    let s = state(doc.clone());
    let plain = Utf16MergeContext::standalone(&s).unwrap();
    assert_eq!(
        [plain.chunks().is_none(), plain.siblings().is_none()]
            .map(|b| b.to_string())
            .as_slice(),
        fixture("plain")
    );
    let session = Utf16MergeSession::new(s.clone(), s, DiffConfig::default());
    let pair = [Side::A, Side::B].map(|s| Utf16MergeContext::Pane(&session, s));
    let [a, b] = pair.each_ref().map(|p| {
        let (chunks, side) = p.chunks().unwrap();
        assert!(chunks.is_empty());
        if side == Side::A { "a" } else { "b" }
    });
    let siblings = pair.each_ref().map(|p| {
        p.siblings()
            .unwrap()
            .iter()
            .zip([Side::A, Side::B])
            .all(|(state, side)| std::ptr::eq(*state, session.state(side)))
            .to_string()
    });
    assert_eq!(vec![a, b, &siblings[0], &siblings[1]], fixture("pair"));
    let s = unified(
        "prefix dog suffix",
        "prefix cat suffix",
        Utf16UnifiedMergeConfig {
            merge_controls: Some(false),
            gutter: Some(false),
            allow_inline_diffs: Some(true),
            highlight_changes: Some(false),
            ..Default::default()
        },
    );
    let ctx = Utf16MergeContext::standalone(&s).unwrap();
    assert_eq!(ctx.chunks().unwrap().1, Side::B);
    assert!(ctx.siblings().is_none());
    let mut cache = Utf16UnifiedWidgets::default();
    let widgets = cache.update(&s, 0..s.text().len()).unwrap();
    let body = &widgets[0].widget;
    let inline = inline_merge_chunk_utf16(&s, 0).unwrap().unwrap();
    let original = &body.original;
    let deleted = String::from_utf16(
        &original
            .slice_units(inline.deleted[0].original.clone(), &[10])
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        [
            (!unified_merge_gutter_utf16(&s, 0..s.text().len(), false)
                .unwrap()
                .unwrap()
                .is_empty())
            .to_string(),
            body.controls.is_some().to_string(),
            body.lines.len().to_string(),
            deleted
        ]
        .as_slice(),
        fixture("configured")
    );
    assert!(
        unified_merge_block_paint_utf16(&s, 0, true, false)
            .unwrap()
            .is_none()
    );
    assert!(accept_chunk_utf16(&s, None).unwrap().is_some());
    assert!(cache.update(&state(doc), 0..0).unwrap().is_empty());
}

#[test]
fn unified_string_original_and_nullable_marks_match_chromium() {
    for (name, flag) in [("options-null", None), ("options-false", Some(false))] {
        let ext = codemirror_merge::stock::unified_merge_view_from_units(
            &[97, 13, 98, 13, 10, 99, 0xd800, 10],
            Utf16UnifiedMergeConfig {
                merge_controls: flag,
                gutter: flag,
                highlight_changes: flag,
                ..Default::default()
            },
        )
        .unwrap();
        let s = EditorState::new_with_extensions(
            TextInput::Text(&text("different")),
            EditorSelection::single(0, 0),
            ext,
        )
        .unwrap();
        let range = 0..s.text().len();
        let widgets = Utf16UnifiedWidgets::default()
            .update(&s, range.clone())
            .unwrap();
        let w = &widgets[0].widget;
        let gutter = unified_merge_gutter_utf16(&s, range, false)
            .unwrap()
            .unwrap();
        assert_eq!(
            [
                json!(w.original.to_lines()).to_string(),
                w.lines.iter().any(|l| !l.changed.is_empty()).to_string(),
                (!gutter.is_empty()).to_string(),
                w.controls.is_some().to_string()
            ]
            .as_slice(),
            fixture(name)
        );
    }
}

#[test]
fn expanded_gap_is_retained_until_the_changes_are_rebuilt() {
    let original = "deleted\n".repeat(2005) + "tail";
    let s = unified(&original, "tail", Default::default());
    let mut cache = Utf16UnifiedWidgets::default();
    let widget = cache.update(&s, 0..0).unwrap().pop().unwrap().widget;
    assert!(widget.gap.is_some());
    assert!(cache.expand(&widget).unwrap());
    assert!(!cache.expand(&widget).unwrap());
    assert!(cache.update(&s, 1..4).unwrap().is_empty());
    let expanded = cache.update(&s, 0..0).unwrap().pop().unwrap().widget;
    assert_eq!(expanded.lines.len(), 2005);
    assert!(expanded.gap.is_none());
    let s = update_original(&s, 0..7, "rebuilt");
    let fresh = cache.update(&s, 0..0).unwrap().pop().unwrap().widget;
    assert!(fresh.gap.is_some());
    assert!(!cache.expand(&widget).unwrap());
}

#[cfg(windows)]
fn pair_replay(mut host: impl FnMut(Value) -> Value) {
    let mut a = vec!["A".repeat(24), "shared".into()];
    a.extend((0..24).map(|i| format!("row{i}")));
    let mut b = a.clone();
    b[0] = "B".into();
    a[17] = "OLD".into();
    b[17] = "NEW".into();
    let mut pair = Utf16MergeSession::new(
        state(text(&a.join("\n"))),
        state(text(&b.join("\n"))),
        DiffConfig::default(),
    );
    pair.set_revert_control_destination(Some(Side::B));
    host(json!({"op":"pair","lines":[a,b]}));
    for (name, side, len, scroll, line) in [
        ("start", None, 0, None, 1),
        ("down", None, 0, Some(20), 1),
        ("edit-b", Some(Side::B), 55, None, 1),
        ("far", None, 0, Some(380), 16),
        ("edit-a-far", Some(Side::A), 75, None, 16),
        ("return", None, 0, Some(0), 1),
    ] {
        if let Some(side) = side {
            let i = usize::from(side == Side::B);
            let inserted =
                host(json!({"op":"edit","pane":i,"text":if i==0 {"A"} else {"B"}.repeat(len)}));
            let doc = pair.state(side).text();
            let changes = edit(doc, doc.line(1).unwrap().range, inserted.as_str().unwrap());
            pair.dispatch(
                side,
                &[TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&changes)),
                    ..Default::default()
                }],
            )
            .unwrap();
        }
        let measured = host(json!({"op":"measure", "scroll":scroll}));
        let heights: [Vec<f64>; 2] = serde_json::from_value(measured["heights"].clone()).unwrap();
        let layout = pair
            .wrapped_layout(
                heights.each_ref().map(Vec::as_slice),
                measured["top"].as_f64().unwrap(),
                100.,
            )
            .unwrap();
        let pads = [0, 1].map(|i| {
            layout.panes[i]
                .line_tops
                .iter()
                .enumerate()
                .map(|(j, y)| {
                    y - if j == 0 {
                        0.
                    } else {
                        layout.panes[i].line_tops[j - 1] + heights[i][j - 1]
                    }
                })
                .collect::<Vec<_>>()
        });
        // The host may render controls beyond the clipped scroll container.
        let a = pair.state(Side::A).text().clone();
        let controls = pair
            .update_revert_controls([0..a.len(), 0..pair.state(Side::B).text().len()], |at| {
                let i = a.line_at(at)?.number - 1;
                Some(layout.panes[0].line_tops[i] - pads[0][i])
            })
            .unwrap();
        let buttons: Vec<_> = controls.iter().map(|c| json!([c.chunk, c.top])).collect();
        let report = host(
            json!({"op":"show","pads":pads,"scroll":layout.scroll_top,"line":line,"buttons":buttons}),
        );
        assert_eq!(
            report.as_str().unwrap().split('\t').collect::<Vec<_>>(),
            fixture(name),
            "{name}"
        );
    }
}

fn widgets_replay(mut host: impl FnMut(Value) -> Value) {
    let mut lines: Vec<_> = (0..260).map(|i| format!("common line {i}")).collect();
    lines[180] = "OLD-180".into();
    let original = lines.join("\n");
    lines[180] = "NEW-180".into();
    let mut s = unified(
        &original,
        &lines.join("\n"),
        Utf16UnifiedMergeConfig::default(),
    );
    let ctx = Utf16MergeContext::standalone(&s).unwrap();
    assert_eq!(
        vec![
            if ctx.chunks().unwrap().1 == Side::B {
                "b"
            } else {
                "a"
            },
            &ctx.siblings().is_none().to_string(),
            &(!unified_merge_gutter_utf16(&s, 0..s.text().len(), false)
                .unwrap()
                .unwrap()
                .is_empty())
            .to_string()
        ],
        fixture("unified")
    );
    let mut cache = Utf16UnifiedWidgets::default();
    let mut previous = None;
    for (name, away) in [
        ("unseen", true),
        ("first-show", false),
        ("away", true),
        ("remount", false),
        ("away-again", true),
        ("rebuilt", false),
    ] {
        match name {
            "first-show" => s = update_original(&s, 0..0, "+"),
            "remount" => {
                let changes = edit(s.text(), 0..0, "prefix\n");
                s = s
                    .prepare_transaction(&[TransactionSpec {
                        changes: Some(TransactionChanges::Prepared(&changes)),
                        ..Default::default()
                    }])
                    .unwrap()
                    .apply()
                    .unwrap()
                    .state;
            }
            "rebuilt" => {
                let range = unified_merge_state_utf16(&s)
                    .unwrap()
                    .unwrap()
                    .original()
                    .line(181)
                    .unwrap()
                    .range;
                s = update_original(&s, range, "REBUILT");
            }
            _ => (),
        }
        // Publish the accepted state while the widget is still offscreen.
        cache.update(&s, 0..80).unwrap();
        let draft = s.text();
        let lines: Vec<_> = draft
            .to_lines()
            .iter()
            .map(|u| String::from_utf16(u).unwrap())
            .collect();
        let visible =
            host(json!({"op":"viewport", "lines":lines, "scroll":if away {0} else {3600}}));
        let [first, last]: [usize; 2] = serde_json::from_value(visible).unwrap();
        let items = cache
            .update(
                &s,
                draft.line(first + 1).unwrap().range.start..draft.line(last + 1).unwrap().range.end,
            )
            .unwrap();
        let far = items.iter().find(|w| w.at > 1500);
        let data = far.map(|item| {
            let w = &item.widget;
            let rows: Vec<_> = w.lines.iter().map(|l| String::from_utf16(&w.original.slice_units(l.range.clone(), &[10]).unwrap()).unwrap()).collect();
            let same = previous.as_ref().is_some_and(|old| Arc::ptr_eq(old,w));
            previous = Some(w.clone());
            json!({"at":item.at,"line":draft.line_at(item.at).unwrap().number-1,"id":format!("{:p}",Arc::as_ptr(w)),"rows":rows,"controls":w.controls.as_ref().unwrap().iter().map(|v|String::from_utf16(v).unwrap().to_lowercase()).collect::<Vec<_>>(),"same":same})
        });
        let report = host(json!({"op":"widget","item":data}));
        assert_eq!(
            report.as_str().unwrap().split('\t').collect::<Vec<_>>(),
            fixture(name),
            "{name}"
        );
    }
}

#[test]
fn offscreen_widget_content_matches_chromium() {
    widgets_replay(|req| {
        if req["op"] == "viewport" {
            let first = req["scroll"].as_u64().unwrap() / 20;
            return json!([first, first + 4]);
        }
        let w = &req["item"];
        if w.is_null() {
            return json!("-\t-\t-\tfalse");
        }
        json!(format!(
            "{}\t{}\t{}\t{}",
            w["at"],
            w["rows"],
            w["controls"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap())
                .collect::<Vec<_>>()
                .join(","),
            w["same"]
        ))
    });
}

#[test]
fn wrapped_extent_and_clipping_use_one_scroll_offset() {
    let pair = Utf16MergeSession::new(
        state(text("a\nsame\nz")),
        state(text("bbb\nsame\nz")),
        DiffConfig::default(),
    );
    let l = pair
        .wrapped_layout([&[11., 7., 5.], &[40., 7., 5.]], 100., 10.)
        .unwrap();
    assert_eq!((l.content_height, l.scroll_top), (52., 42.));
    assert_eq!(l.panes[0].line_tops, [0., 40., 47.]);
    assert_eq!(l.panes[0].viewport, 2..8);
    assert_eq!(l.panes[1].viewport, 4..10);
    assert!(pair.wrapped_layout([&[], &[]], 0., 10.).is_none());
}

#[cfg(windows)]
#[test]
fn replay_against_mounted_windows_controls() {
    let mut wpf = wpf::Wpf::new();
    pair_replay(|r| wpf.request(r));
    widgets_replay(|r| wpf.request(r));
    routed::replay(|r| wpf.request(r));
    split::replay(|r| wpf.request(r));
    split::offset_origins(|r| wpf.request(r));
    virtual_rows::replay(|r| wpf.request(r));
    controls::replay(|r| wpf.request(r));
}
