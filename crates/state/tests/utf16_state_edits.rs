use codemirror_state::{
    Assoc, EditError, MapMode,
    utf16::{Change, ChangeSet, EditorSelection, EditorState, SelectionRange, Text},
};
use serde_json::{Value, json};

fn lines(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn number(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn change_set(value: &Value, length: usize) -> ChangeSet {
    let edits = value.as_array().unwrap().iter().map(|spec| {
        Change::new(
            number(&spec["from"])..number(&spec["to"]),
            lines(&spec["insert"]),
        )
    });
    ChangeSet::of(length, edits).unwrap()
}

fn wire(changes: &ChangeSet) -> Value {
    Value::Array(
        changes
            .sections()
            .map(|(size, insert)| match insert {
                None => json!(size),
                Some(insert) => {
                    let mut part = vec![json!(size)];
                    if !insert.is_empty() {
                        part.extend(insert.to_lines().into_iter().map(|line| json!(line)));
                    }
                    Value::Array(part)
                }
            })
            .collect(),
    )
}

fn selection(value: &EditorSelection) -> Value {
    let ranges: Vec<_> = value
        .ranges()
        .iter()
        .map(|r| [r.anchor(), r.head(), r.from(), r.to()])
        .collect();
    json!({"main": value.main_index(), "ranges": ranges})
}

#[test]
fn lossless_text_edits_match_pinned_utf16_units() {
    for row in include_str!("fixtures/utf16_state_edits.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let text = lines(&row["lines"]);
        match row["kind"].as_str().unwrap() {
            "state" => {
                let caret = number(&row["caret"]);
                let start = EditorSelection::single(caret, caret);
                let state = EditorState::new(text.clone(), start.clone()).unwrap();
                let change = change_set(&row["edits"], text.len());
                let tx = state.update(&change, None).unwrap();
                let positions: Vec<_> = (0..=text.len())
                    .map(|at| {
                        [
                            change.map_pos(at, Assoc::Before, MapMode::Simple),
                            change.map_pos(at, Assoc::After, MapMode::Simple),
                        ]
                    })
                    .collect();
                assert_eq!(json!(positions), row["positions"], "{name}");
                assert_eq!(wire(&change), row["wire"], "{name}: forward");
                assert_eq!(wire(&tx.inverse), row["inverse"], "{name}: inverse");
                assert_eq!(tx.state.text(), &lines(&row["result"]), "{name}");
                assert_eq!(
                    tx.state.selection().main().head(),
                    number(&row["selection"]),
                    "{name}"
                );
                let restored = tx.state.update(&tx.inverse, Some(start)).unwrap().state;
                assert_eq!(restored, state, "{name}: restore");
            }
            "compose" => {
                let first = change_set(&row["first"], text.len());
                let second = change_set(&row["second"], first.new_length());
                let combined = first.compose(&second).unwrap();
                assert_eq!(wire(&combined), row["wire"], "{name}");
                let result = combined.apply(&text).unwrap();
                assert_eq!(result, lines(&row["result"]), "{name}");
                assert_eq!(result, second.apply(&first.apply(&text).unwrap()).unwrap());
            }
            "rebase" => {
                let first = change_set(&row["first"], text.len());
                let second = change_set(&row["second"], text.len());
                let after_first = second.map(&first, false).unwrap();
                let after_second = first.map(&second, true).unwrap();
                assert_eq!(wire(&after_first), row["afterA"], "{name}");
                assert_eq!(wire(&after_second), row["afterB"], "{name}");
                let expected = lines(&row["result"]);
                assert_eq!(
                    after_first.apply(&first.apply(&text).unwrap()).unwrap(),
                    expected
                );
                assert_eq!(
                    after_second.apply(&second.apply(&text).unwrap()).unwrap(),
                    expected
                );
            }
            "selection" => {
                let ranges: Vec<[usize; 2]> =
                    serde_json::from_value(row["initial"].clone()).unwrap();
                let initial = EditorSelection::new(
                    ranges
                        .into_iter()
                        .map(|[a, b]| SelectionRange::new(a, b))
                        .collect(),
                    number(&row["primary"]),
                )
                .unwrap();
                let change = change_set(&row["edits"], text.len());
                assert_eq!(selection(&initial), row["before"], "{name}");
                assert_eq!(
                    selection(&initial.map(&change, Assoc::Before).unwrap()),
                    row["after"],
                    "{name}"
                );
                let state = EditorState::new(text, initial.clone()).unwrap();
                assert_eq!(state.selection().ranges(), &[initial.main()]);
            }
            _ => panic!("unknown replay kind: {name}"),
        }
    }
}

#[test]
fn unit_edits_reject_wrong_lengths_and_selections_without_changing_the_state() {
    let state = EditorState::new(
        Text::from_lines(&[&[0xd83d, 0xde00]]).unwrap(),
        EditorSelection::single(1, 1),
    )
    .unwrap();
    let half = Text::from_lines(&[&[0xd83d]]).unwrap();
    let retained = state.clone();
    let unrelated = ChangeSet::of(1, [Change::new(0..1, half.clone())]).unwrap();
    let valid = ChangeSet::of(2, [Change::new(0..2, half)]).unwrap();
    assert_eq!(
        state.update(&unrelated, None),
        Err(EditError::MismatchedLength)
    );
    assert_eq!(
        state.update(&valid, Some(EditorSelection::single(2, 2))),
        Err(EditError::InvalidSelection)
    );
    assert_eq!(state, retained);
}
