use std::time::Duration;

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditError, EditorSelection, EditorState, Extension,
    LINE_SEPARATOR, READ_ONLY, SelectionRange, Text,
    view::{
        EditorView, ScrollRequest,
        input::{ObservedSelection, SelectionOrigin, plan_observed_selection},
    },
};
use serde_json::{Value, json};

fn decode(text: &Text, ranges: &[Value], main: usize) -> EditorSelection {
    let ranges: Vec<_> = ranges
        .iter()
        .map(|range| json!({"anchor": range[0], "head": range[1]}))
        .collect();
    EditorSelection::from_utf16_json(&json!({"ranges": ranges, "main": main}), text).unwrap()
}

fn record(selection: &EditorSelection, text: &Text) -> Vec<Value> {
    let wire = selection.to_utf16_json(text).unwrap();
    wire["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .zip(selection.ranges())
        .map(|(range, native)| {
            let assoc = match native.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            };
            json!([range["anchor"], range["head"], assoc])
        })
        .collect()
}

#[test]
fn selection_only_transactions_match_the_pinned_browser() {
    let capture = include_str!("fixtures/view_observed_selection.jsonl");
    assert_eq!(capture.lines().count(), 20);
    for line in capture.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = &row["name"];
        let text = if let Some(lines) = row["lines"].as_array() {
            let lines: Vec<_> = lines.iter().map(|line| line.as_str().unwrap()).collect();
            Text::from_lines(&lines)
        } else {
            Text::new(row["doc"].as_str().unwrap())
        };
        assert_eq!(text.as_str(), row["doc"], "{name}");
        let old = decode(
            &text,
            row["old"].as_array().unwrap(),
            row["main"].as_u64().unwrap().try_into().unwrap(),
        );
        let next = decode(&text, std::slice::from_ref(&row["next"]), 0).main();
        let atoms: Vec<_> = row["atoms"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|pair| decode(&text, std::slice::from_ref(pair), 0).main().range())
            .collect();
        let last_origin = row["origin"].as_str().map(|origin| {
            let origin = match origin {
                "keyboard" => SelectionOrigin::Keyboard,
                "pointer" => SelectionOrigin::Pointer,
                _ => unreachable!(),
            };
            (origin, Duration::from_millis(row["age"].as_u64().unwrap()))
        });
        let mut view = EditorView::new(
            EditorState::create_from_text(
                text.clone(),
                Some(old),
                Extension::group([
                    ALLOW_MULTIPLE_SELECTIONS.of(true),
                    READ_ONLY.of(row["readOnly"] == true),
                    row["separator"]
                        .as_str()
                        .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.to_owned())),
                ]),
            )
            .unwrap(),
        );
        let result = plan_observed_selection(
            view.state(),
            ObservedSelection {
                range: next,
                focused: row["unfocused"] != true,
                editable: row["noneditable"] != true,
                composing: row["composing"] == true,
                last_origin,
                atoms: &atoms,
            },
        )
        .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let actual = result.map(|tr| {
            assert!(tr.changes().is_empty(), "{name}: selection edited text");
            let actual = json!({
                "event": tr.user_event(),
                "scroll": tr.scroll_into_view(),
                "ranges": record(tr.selection().unwrap(), &text),
                "main": tr.selection().unwrap().main_index(),
            });
            view.update(tr, (), |_| (None, ())).unwrap();
            assert_eq!(view.state().text(), &text, "{name}: raw bytes");
            let scroll = view.take_scroll_request();
            if row["result"]["scroll"] == true {
                let Some(ScrollRequest::Reveal(target)) = scroll else {
                    panic!("{name}: no reveal request");
                };
                assert!(target.range.eq_with_assoc(&view.state().selection().main()));
            } else {
                assert!(scroll.is_none(), "{name}: unexpected reveal request");
            }
            actual
        });
        assert_eq!(json!(actual), row["result"], "{name}");
    }
}

#[test]
fn selection_checks_boundaries_only_on_the_paths_that_use_them() {
    let state = EditorState::new("a😀\r\nbc");
    let invalid_atom = 1..6; // Splits CRLF.
    let mut input = ObservedSelection {
        range: SelectionRange::new(5, 5),
        focused: true,
        editable: true,
        composing: false,
        last_origin: None,
        atoms: std::slice::from_ref(&invalid_atom),
    };
    assert!(plan_observed_selection(&state, input).unwrap().is_some());
    input.last_origin = Some((SelectionOrigin::Pointer, Duration::ZERO));
    assert_eq!(
        plan_observed_selection(&state, input).unwrap_err(),
        EditError::InvalidRange
    );
    input.range = EditorSelection::cursor(0, Some(Assoc::Before), Some(1), Some(1.0));
    assert!(plan_observed_selection(&state, input).unwrap().is_none());
    input.atoms = &[];
    for invalid in [2, 6, 99] {
        input.range = SelectionRange::new(0, invalid);
        assert_eq!(
            plan_observed_selection(&state, input).unwrap_err(),
            EditError::InvalidSelection
        );
    }
    let state = EditorState::create_from_text(
        state.text().clone(),
        Some(
            EditorSelection::new(
                vec![SelectionRange::new(1, 5), SelectionRange::new(7, 7)],
                1,
            )
            .unwrap(),
        ),
        ALLOW_MULTIPLE_SELECTIONS.of(true),
    )
    .unwrap();
    input.composing = true;
    input.range = SelectionRange::new(2, 5);
    assert_eq!(
        plan_observed_selection(&state, input).unwrap_err(),
        EditError::InvalidSelection,
        "merging with a secondary range must not hide invalid primary coordinates",
    );
}
