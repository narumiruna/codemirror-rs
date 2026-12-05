use std::sync::Arc;

use codemirror_rs::{
    Assoc,
    utf16::{
        ChangeSpec, EditorSelection, EditorState, SelectionRange, StateConfig, Text, TextInput,
        TransactionChanges, TransactionSpec,
        view::{
            CURSOR_SCROLL_MARGIN, CursorScrollMargin, EditorView, SCROLL_INTO_VIEW, ScrollStrategy,
            ScrollTarget, TransactionStep,
        },
    },
};
use serde_json::{Value, json};

fn strategy(value: &str) -> ScrollStrategy {
    match value {
        "nearest" => ScrollStrategy::Nearest,
        "start" => ScrollStrategy::Start,
        "center" => ScrollStrategy::Center,
        "end" => ScrollStrategy::End,
        _ => panic!("unknown scroll strategy: {value}"),
    }
}

fn step(state: &EditorState, value: &Value) -> TransactionStep {
    let changes =
        serde_json::from_value::<Option<(usize, usize, Vec<u16>)>>(value["edit"].clone()).unwrap();
    let changes: Vec<_> = changes
        .iter()
        .map(|(from, to, units)| ChangeSpec {
            range: *from..*to,
            insert: TextInput::Units(units),
        })
        .collect();
    let explicit = value["explicit"].as_array().into_iter().flatten();
    let mut effects: Vec<_> = explicit
        .map(|input| {
            let (anchor, head, x, y, x_margin, y_margin): (usize, usize, String, String, f64, f64) =
                serde_json::from_value(input.clone()).unwrap();
            SCROLL_INTO_VIEW.of(ScrollTarget {
                range: SelectionRange::new(anchor, head),
                x: strategy(&x),
                y: strategy(&y),
                x_margin,
                y_margin,
            })
        })
        .collect();
    if value["phrase"] == true {
        let phrases = Arc::new(
            [(
                "test".encode_utf16().collect(),
                "changed".encode_utf16().collect(),
            )]
            .into_iter()
            .collect(),
        );
        effects.push(StateConfig::default().with_phrases(phrases).append());
    }
    let selection = serde_json::from_value::<Option<[usize; 2]>>(value["selection"].clone())
        .unwrap()
        .map(|[anchor, head]| EditorSelection::single(anchor, head));
    let candidate = state
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&changes)),
            selection: selection.as_ref(),
            effects: &effects,
            scroll_into_view: value["scroll"] == true,
            ..Default::default()
        }])
        .unwrap();
    TransactionStep::apply(candidate).unwrap()
}

#[test]
fn reveal_targets_match_the_pinned_browser_for_lossless_batches() {
    for line in include_str!("fixtures/view_utf16_scroll_target.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let mut state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            CURSOR_SCROLL_MARGIN.of(CursorScrollMargin { x: 7.0, y: 11.0 }),
        )
        .unwrap();
        let mut view = EditorView::new(state.clone());
        let mut steps = Vec::new();
        for spec in row["steps"].as_array().unwrap() {
            let transaction = step(&state, spec);
            state = transaction.transaction().state.clone();
            steps.push(transaction);
        }
        view.update(steps).unwrap();
        let targets: Vec<_> = view
            .take_scroll_target()
            .into_iter()
            .map(|target| {
                let side = match target.range.assoc() {
                    None => 0,
                    Some(Assoc::Before) => -1,
                    Some(Assoc::After) => 1,
                };
                (
                    target.range.anchor(),
                    target.range.head(),
                    target.x,
                    target.y,
                    target.x_margin,
                    target.y_margin,
                    side,
                )
            })
            .collect();
        let expected: Vec<_> = row["targets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| {
                let (anchor, head, x, y, x_margin, y_margin, side): (
                    usize,
                    usize,
                    String,
                    String,
                    f64,
                    f64,
                    i32,
                ) = serde_json::from_value(value.clone()).unwrap();
                (
                    anchor,
                    head,
                    strategy(&x),
                    strategy(&y),
                    x_margin,
                    y_margin,
                    side,
                )
            })
            .collect();
        assert_eq!(targets, expected, "{}", row["name"]);
        assert!(view.take_scroll_target().is_none());
    }
}

#[test]
fn pending_reveal_maps_across_updates_until_the_host_takes_it() {
    let state = EditorState::new(
        Text::from_lines(&[&[0xd83d, 0xde00, 0xdc00]]).unwrap(),
        EditorSelection::single(0, 0),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let change = step(
        view.state(),
        &json!({"explicit": [[3, 1, "center", "end", 3, 9]]}),
    );
    view.update([change]).unwrap();
    let edit = step(view.state(), &json!({"edit": [0, 0, [0xd800]]}));
    view.update([edit]).unwrap();
    let target = view.take_scroll_target().unwrap();
    assert_eq!(target.range, SelectionRange::new(4, 2));
    assert_eq!((target.x_margin, target.y_margin), (3.0, 9.0));
    assert!(view.take_scroll_target().is_none());
}
