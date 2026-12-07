//! Installed Commands and History bindings on WPF-arranged UTF-16 display runs.

use codemirror_rs::{
    Assoc, Transaction,
    commands::bindings::CommandId,
    utf16::{
        EditorSelection, EditorState, Extension, TextInput, TransactionSpec, UnitRange,
        command_keys::{CommandGeometry, CommandKeyDispatcher},
        commands::{bidi_group_geometry, wrapped_block_geometry},
        language::{code_folding, fold_effect, folded_ranges},
        setup::basic_setup,
        view::{
            EditorView,
            decorations::{Decoration, DecorationSet, WidgetSpec},
            display::{DisplayBlockKind, DisplayRun, plan_display},
            keymap::{KeyEvent, KeyModifiers, KeyPlatform},
        },
    },
    view::{ScrollRect, bidi::Direction},
};
use serde_json::{Value, json};
use std::{cell::RefCell, ops::Range, time::Duration};
#[path = "host.rs"]
mod host;
#[path = "signed.rs"]
mod signed;
use codemirror_rs::utf16::view::selection_layers::draw_selection_markers;
use host::{Host, Rows, side_value};

use super::{history_status, records};
fn number(v: &Value) -> usize {
    serde_json::from_value(v.clone()).unwrap()
}

fn layout(host: &mut Host, state: &EditorState, case: &Value) -> (Vec<Range<usize>>, Value) {
    let mut decor = vec![];
    folded_ranges(state).between(0, state.text().len(), |fold| {
        decor.push(UnitRange::new(
            fold.from,
            fold.to,
            Decoration::replace(Some(16), Default::default()),
        ));
        true
    });
    if let Some(pos) = case["widget"].as_u64() {
        let p = pos as usize;
        decor.push(UnitRange::new(
            p,
            p,
            Decoration::widget(
                44,
                WidgetSpec {
                    side: 1,
                    ..Default::default()
                },
            ),
        ));
    }
    let set = DecorationSet::new(state.text(), decor, true).unwrap();
    let blocks = plan_display(state.text(), &[set]).unwrap();
    let mut lines = Vec::new();
    for block in &blocks {
        let DisplayBlockKind::Line(runs) = &block.kind else {
            panic!("unexpected block widget")
        };
        let mut items = Vec::new();
        for run in runs {
            items.push(match run {
                DisplayRun::Text(r) => {
                    let text = String::from_utf16(&state.slice_doc(r.clone()).unwrap()).unwrap();
                    json!({"from": r.start, "to": r.end, "text": text})
                }
                DisplayRun::Widget { range, decoration } => {
                    let width = decoration.widget_value().unwrap();
                    json!({"from": range.start, "to": range.end, "width": width})
                }
            });
        }
        lines.push(json!({"from": block.range.start, "to": block.range.end, "runs": items}));
    }
    let heights =
        host.call(json!({"op":"layout","rtl":case["rtl"],"width":case["width"],"lines":lines}));
    (
        blocks.into_iter().map(|b| b.range).collect(),
        heights[0].clone(),
    )
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} (tolerance {tolerance})"
    );
}

fn check_motion(scene: &str, step: &Value, ranges: &[Value], coords: &[[f64; 3]]) {
    let expected = step["ranges"].as_array().unwrap();
    assert_eq!(ranges.len(), expected.len());
    for (j, (r, b)) in ranges.iter().zip(expected).enumerate() {
        let (actual, want) = (r.as_array().unwrap(), b.as_array().unwrap());
        assert_eq!(&actual[..4], &want[..4], "{scene}: {}", step["chord"]);
        close(coords[j][0], step["carets"][j][0].as_f64().unwrap(), 5.);
        close(coords[j][1], step["carets"][j][1].as_f64().unwrap(), 3.);
        match (actual[4].as_f64(), want[4].as_f64()) {
            (Some(a), Some(b)) => close(a, b, 0.1),
            _ => assert_eq!(actual[4], want[4]),
        }
    }
}

#[test]
fn wpf_alt_up_and_history_publish_the_number_selection() {
    use codemirror_rs::{
        commands::bindings::{default_keymap, history_keymap},
        utf16::{
            StateConfig,
            commands::history,
            history::history_field_json,
            numeric,
            view::{keymap::keymap_input, numeric::EditorView as NumberView},
        },
    };
    let mut rows =
        include_str!("../../../commands/tests/fixtures/projected_motion/number_dispatch.jsonl")
            .lines()
            .map(|s| serde_json::from_str::<Value>(s).unwrap());
    let table = rows.next().unwrap();
    let row = rows
        .find(|s| {
            s["steps"].as_array().is_some_and(|steps| {
                steps.len() == 3 && steps[1]["op"] == "undo" && steps[2]["op"] == "redo"
            })
        })
        .unwrap();
    let fields = [history_field_json("history")];
    let ext = Extension::group([
        StateConfig::new(&[], true).into(),
        history(Default::default()),
        keymap_input(default_keymap()),
        keymap_input(history_keymap()),
    ]);
    let mut view = NumberView::new(
        numeric::EditorState::from_json_with_extensions(&row["start"].to_string(), ext, &fields)
            .unwrap(),
    );
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Windows);
    let mut host = Host::open();
    for (i, chord) in ["Alt-ArrowUp", "Ctrl-Z", "Ctrl-Y"].into_iter().enumerate() {
        let mut offset = 0;
        let lines=view.state().snapshot().text().to_lines().into_iter().map(|units| {
            let from=offset;
            let to=from+units.len(); offset=to+1;
            json!({"from":from,"to":to,"runs":[{"from":from,"to":to,"text":String::from_utf16(&units).unwrap()}]})
        }).collect::<Vec<_>>();
        host.call(json!({"op":"layout","width":200,"rtl":false,"lines":lines}));
        let (code, shift, control, alt): (u16, bool, bool, bool) =
            serde_json::from_value(host.call(json!({"op":"key","chord":chord}))).unwrap();
        let key = KeyEvent::from_legacy_key_code(
            None,
            code,
            KeyModifiers {
                shift,
                control,
                alt,
                ..Default::default()
            },
            KeyPlatform::Windows,
        );
        let result = keys
            .dispatch_number(
                &mut view,
                "editor",
                key,
                Duration::from_secs(i as u64 + 1),
                Default::default(),
            )
            .unwrap();
        assert!(result.key.handled && result.update.is_some(), "{chord}");
        let saved: Value =
            serde_json::from_str(&view.state().to_json_with_fields(&fields).unwrap()).unwrap();
        assert_eq!(
            saved,
            table["states"][number(&row["steps"][i]["state"])],
            "{chord}"
        );
    }
}

#[test]
fn installed_keys_on_measured_display_lines() {
    let host = RefCell::new(Host::open());
    for case in records().skip(2) {
        let name = case["name"].as_str().unwrap();
        let units: Vec<_> = case["doc"].as_str().unwrap().encode_utf16().collect();
        let starts = case["starts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| EditorSelection::cursor(number(p), None, None, None))
            .collect();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::new(starts, 1).unwrap(),
            Extension::group([basic_setup(), code_folding()]),
        )
        .unwrap();
        let mut view = EditorView::new(state);
        let mut dispatcher = CommandKeyDispatcher::new(KeyPlatform::Windows);
        if let Some(fold) = case["fold"].as_array() {
            view.dispatch(&[TransactionSpec {
                effects: &[fold_effect().of(number(&fold[0])..number(&fold[1]))],
                ..Default::default()
            }])
            .unwrap();
        }
        let (blocks, heights) = layout(&mut host.borrow_mut(), view.state(), &case);
        let [left, top, right, bottom, text_height]: [f64; 5] =
            serde_json::from_value(heights["frame"].clone()).unwrap();
        let content = ScrollRect {
            left,
            top,
            right,
            bottom,
        };
        let widget_bounds = heights["widgets"].as_array().unwrap();
        let expected_widgets = [&case["foldBox"], &case["widgetBox"]]
            .into_iter()
            .filter(|v| !v.is_null());
        assert_eq!(widget_bounds.len(), expected_widgets.clone().count());
        for (w, reference) in widget_bounds.iter().zip(expected_widgets) {
            assert_eq!(w[4].as_f64(), reference[2].as_f64());
            assert_eq!(w[5].as_f64(), reference[3].as_f64());
            close(w[2].as_f64().unwrap(), reference[0].as_f64().unwrap(), 5.);
            close(w[3].as_f64().unwrap(), reference[1].as_f64().unwrap(), 3.);
        }
        if name == "joined" {
            let before = view.state().clone();
            let declined = dispatcher
                .dispatch(
                    &mut view,
                    "editor",
                    KeyEvent::new("End", Default::default()),
                    Duration::ZERO,
                    CommandGeometry::default(),
                )
                .unwrap();
            assert!(
                declined.key.handled && declined.command.is_none() && declined.update.is_none()
            );
            assert!(before.same_snapshot(view.state())); // No logical-line fallback.
        }
        let mut trace = vec![];
        for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let chord = step["chord"].as_str().unwrap();
            let observed = host.borrow_mut().call(json!({"op":"key","chord":chord}));
            let (code, shift, control, alt): (u16, bool, bool, bool) =
                serde_json::from_value(observed.clone()).unwrap();
            let event = KeyEvent::from_legacy_key_code(
                None,
                code,
                KeyModifiers {
                    shift,
                    control,
                    alt,
                    ..Default::default()
                },
                KeyPlatform::Windows,
            );
            let start = view.state().clone();
            let direction = if heights["rtl"] == true {
                Direction::Rtl
            } else {
                Direction::Ltr
            };
            let mut horizontal = bidi_group_geometry(&start, |_| direction);
            let rows = || Rows {
                host: &host,
                state: &start,
                content,
                text_height,
                rtl: direction == Direction::Rtl,
            };
            let mut vertical = rows();
            let mut boundary = wrapped_block_geometry(
                &start,
                |head| {
                    blocks
                        .iter()
                        .find(|b| b.start <= head && head <= b.end)
                        .cloned()
                },
                |head, dir| Some(rows().edge(head, dir)),
            );
            let result = dispatcher
                .dispatch(
                    &mut view,
                    "editor",
                    event,
                    Duration::from_millis(1000 + i as u64),
                    CommandGeometry {
                        main_direction: Some(direction),
                        horizontal: Some(&mut horizontal),
                        vertical: Some(&mut vertical),
                        line_boundary: Some(&mut boundary),
                        ..Default::default()
                    },
                )
                .unwrap();
            let sel = view.state().selection();
            let ranges = sel
                .ranges()
                .iter()
                .map(|r| {
                    json!([
                        r.anchor(),
                        r.head(),
                        r.assoc().map_or(0, side_value),
                        r.bidi_level(),
                        r.goal_column()
                    ])
                })
                .collect::<Vec<_>>();
            let coords = sel
                .ranges()
                .iter()
                .map(|r| {
                    host.borrow_mut()
                        .bounds(r.head(), r.assoc().unwrap_or(Assoc::After))
                })
                .collect::<Vec<_>>();
            let mut host = host.borrow_mut();
            let markers =
                draw_selection_markers(view.state(), Default::default(), &mut *host).unwrap();
            let rects = markers
                .selection
                .iter()
                .chain(&markers.cursors)
                .map(|m| json!([m.left, m.top, m.width.unwrap_or(2.), m.height, m.class]))
                .collect::<Vec<_>>();
            let samples = case["samples"].as_array().unwrap();
            let final_step = i + 1 == case["steps"].as_array().unwrap().len();
            let positions = samples
                .iter()
                .filter(|_| final_step)
                .map(|s| &s[0])
                .collect::<Vec<_>>();
            let paint =
                host.call(json!({"op":"paint","rects":rects,"positions":positions}))[0].clone();
            let measured = paint["samples"].as_array().unwrap();
            assert_eq!(measured.len(), positions.len());
            for (w, b) in measured.iter().zip(samples) {
                assert_eq!(w[0], b[0]);
                assert_eq!(w[3], b[3], "{name}: selection pixel for glyph {}", w[0]);
                close(w[1].as_f64().unwrap(), b[1].as_f64().unwrap(), 5.);
                close(w[2].as_f64().unwrap(), b[2].as_f64().unwrap(), 3.);
            }
            assert_eq!(
                paint["colors"],
                json!([
                    true,
                    sel.ranges().len() > 1,
                    sel.ranges().iter().any(|r| !r.is_empty())
                ]),
                "{name}: painted markers for {chord}"
            );
            trace.push(json!({"key":chord,"wpfKey":observed,"command":result.command.map(CommandId::upstream_name),
                "hits":std::mem::take(&mut host.hits),"ranges":ranges,"carets":coords,"paint":paint}));
            let transactions = result
                .update
                .iter()
                .flat_map(|u| u.transactions())
                .map(|s| {
                    let tr = s.transaction();
                    json!([
                        tr.annotation(Transaction::user_event_annotation()),
                        tr.scroll_into_view
                    ])
                })
                .collect::<Vec<_>>();
            assert_eq!(json!(transactions), step["transactions"], "{name} {chord}");
            assert_eq!(json!(result.key.handled), step["handled"]);
            assert_eq!(
                history_status(view.state()),
                step["history"],
                "{name} {chord}"
            );
            assert_eq!(view.state().text().to_units(), units);
            assert_eq!(json!(sel.main_index()), step["main"]);
            check_motion(name, step, &ranges, &coords);
            assert_eq!(
                result.command.map(CommandId::upstream_name),
                Some(match chord {
                    "End" => "cursorLineBoundaryForward",
                    "Shift-Home" => "selectLineBoundaryBackward",
                    "Ctrl-u" => "undoSelection",
                    "Alt-u" => "redoSelection",
                    "ArrowLeft" => "cursorCharLeft",
                    "ArrowRight" => "cursorCharRight",
                    "Shift-ArrowLeft" => "selectCharLeft",
                    "Shift-ArrowRight" => "selectCharRight",
                    "Ctrl-Alt-ArrowDown" => "addCursorBelow",
                    "ArrowDown" => "cursorLineDown",
                    "Shift-ArrowUp" => "selectLineUp",
                    _ => panic!("unexpected key {chord}"),
                })
            );
        }
        println!(
            "WPF {}",
            json!({"name":name,"layout":heights,"steps":trace})
        );
    }
}
