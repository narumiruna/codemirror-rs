//! Regenerate with `node crates/state/tests/fixtures/utf16_selection_metadata.mjs <archives>`.

use codemirror_state::{
    Assoc,
    utf16::{
        ChangeSet, EditorSelection, EditorState, SelectionRange, StateConfig, Text, TextInput,
    },
};
use serde_json::{Value, json};

fn number(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn assoc(value: &Value) -> Option<Assoc> {
    match value.as_i64().unwrap_or(0) {
        -1 => Some(Assoc::Before),
        0 => None,
        1 => Some(Assoc::After),
        side => panic!("unknown association: {side}"),
    }
}

fn bidi(value: &Value) -> Option<u8> {
    value.as_u64().map(|level| u8::try_from(level).unwrap())
}

fn goal(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().map(|column| column.parse().unwrap()))
}

fn range(args: &Value) -> SelectionRange {
    let a = number(&args[1]);
    match args[0].as_str().unwrap() {
        "single" => EditorSelection::single(a, number(&args[2])).main(),
        "new" => SelectionRange::new(a, number(&args[2])),
        "cursor" => EditorSelection::cursor(a, assoc(&args[2]), bidi(&args[3]), goal(&args[4])),
        "range" => EditorSelection::range(
            a,
            number(&args[2]),
            goal(&args[3]),
            bidi(&args[4]),
            assoc(&args[5]),
        ),
        "undirectional" => EditorSelection::undirectional_range(a, number(&args[2])),
        kind => panic!("unknown range constructor: {kind}"),
    }
}

fn range_snapshot(range: &SelectionRange) -> Value {
    let side = match range.assoc() {
        Some(Assoc::Before) => -1,
        None => 0,
        Some(Assoc::After) => 1,
    };
    let column = range.goal_column().map(|value| match value {
        f64::INFINITY => "Infinity".to_owned(),
        f64::NEG_INFINITY => "-Infinity".to_owned(),
        _ => value.to_string(),
    });
    json!([
        range.anchor(),
        range.head(),
        range.from(),
        range.to(),
        range.is_empty(),
        side,
        range.bidi_level(),
        column,
        range.undirectional(),
    ])
}

fn selection_snapshot(selection: &EditorSelection) -> Value {
    json!({
        "main": selection.main_index(),
        "ranges": selection.ranges().iter().map(range_snapshot).collect::<Vec<_>>(),
    })
}

fn check_state(state: &EditorState, expected: &Value, name: &str) {
    assert_eq!(state.text().to_json(), expected["lines"], "{name}: text");
    assert_eq!(
        selection_snapshot(state.selection()),
        expected["selection"],
        "{name}: live"
    );
    let wire = state.to_json();
    assert_eq!(wire, expected["wire"], "{name}: wire");
    let restored = EditorState::from_json_with_config(&wire, state.config().clone()).unwrap();
    assert_eq!(
        selection_snapshot(restored.selection()),
        expected["restored"],
        "{name}: restored"
    );
}

#[test]
fn unit_selection_metadata_matches_pinned_state() {
    for row in include_str!("fixtures/utf16_selection_metadata.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let expected = &row["result"];
        let ranges: Vec<_> = row["ranges"]
            .as_array()
            .unwrap()
            .iter()
            .map(range)
            .collect();
        assert_eq!(
            ranges.iter().map(range_snapshot).collect::<Vec<_>>(),
            *expected["constructed"].as_array().unwrap(),
            "{name}: construction"
        );
        let selection = EditorSelection::new(ranges.clone(), number(&row["main"])).unwrap();
        assert_eq!(
            selection_snapshot(&selection),
            expected["selection"],
            "{name}: normalization"
        );
        let Some(lines) = row["lines"].as_str() else {
            continue;
        };
        let text = Text::from_json(lines).unwrap();
        let separator: Vec<_> = row["separator"]
            .as_str()
            .unwrap_or_default()
            .encode_utf16()
            .collect();
        let config = StateConfig::new(&separator, row["multiple"].as_bool().unwrap());
        let state =
            EditorState::new_with_config(TextInput::Text(&text), selection, config).unwrap();
        if let Some(changes) = expected["changes"].as_str() {
            let changes = ChangeSet::from_json(changes).unwrap();
            for (index, side) in [Assoc::Before, Assoc::After].into_iter().enumerate() {
                let directly_mapped: Vec<_> = ranges
                    .iter()
                    .map(|r| range_snapshot(&r.map(changes.desc(), side).unwrap()))
                    .collect();
                let mapped = state.selection().map(&changes, side).unwrap();
                assert_eq!(
                    directly_mapped,
                    *expected["maps"][index]["ranges"].as_array().unwrap(),
                    "{name}: map ranges {side:?}"
                );
                assert_eq!(
                    selection_snapshot(&mapped),
                    expected["maps"][index]["selection"],
                    "{name}: map selection {side:?}"
                );
            }
            let applied = state.update(&changes, None).unwrap();
            assert_eq!(
                selection_snapshot(applied.state.selection()),
                expected["update"],
                "{name}: implicit map"
            );
        } else {
            check_state(&state, &expected["before"], name);
            let insert = Text::from_json(row["insert"].as_str().unwrap())
                .unwrap()
                .to_units();
            let plan = state.replace_selection(TextInput::Units(&insert)).unwrap();
            assert_eq!(
                plan.changes.to_json(),
                expected["replacement"]["changes"],
                "{name}: changes"
            );
            assert_eq!(
                selection_snapshot(&plan.selection),
                expected["replacement"]["selection"],
                "{name}: planned selection"
            );
            let applied = state.update(&plan.changes, Some(plan.selection)).unwrap();
            check_state(&applied.state, &expected["after"], name);
        }
    }
}
