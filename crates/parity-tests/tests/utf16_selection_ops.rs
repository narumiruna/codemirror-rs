use codemirror_rs::{
    Assoc, EditError,
    utf16::{Change, ChangeSet, EditorSelection, EditorState, History, SelectionRange, Text},
};
use serde_json::{Value, json};

fn num(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn assoc(value: &Value) -> Option<Assoc> {
    value.as_i64().and_then(|value| match value.cmp(&0) {
        std::cmp::Ordering::Less => Some(Assoc::Before),
        std::cmp::Ordering::Greater => Some(Assoc::After),
        std::cmp::Ordering::Equal => None,
    })
}

fn range(value: &Value) -> SelectionRange {
    if value[5] == true {
        EditorSelection::undirectional_range(num(&value[0]), num(&value[1]))
    } else {
        EditorSelection::range(
            num(&value[0]),
            num(&value[1]),
            value[4].as_f64(),
            value[3].as_u64().map(|n| u8::try_from(n).unwrap()),
            assoc(&value[2]),
        )
    }
}

fn as_row(range: &SelectionRange) -> Value {
    let assoc = match range.assoc() {
        Some(Assoc::Before) => -1,
        None => 0,
        Some(Assoc::After) => 1,
    };
    json!([
        range.anchor(),
        range.head(),
        range.from(),
        range.to(),
        assoc,
        range.bidi_level(),
        range.goal_column().map(|value| value.to_string()),
        range.undirectional()
    ])
}

fn summary(selection: &EditorSelection) -> Value {
    json!({"main": selection.main_index(), "ranges": selection.ranges().iter().map(as_row).collect::<Vec<_>>()})
}

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/utf16_selection_ops.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
}

#[test]
fn selection_operations_match_pinned_state_in_unit_coordinates() {
    for row in rows().filter(|row| row["kind"] != "history") {
        let name = row["name"].as_str().unwrap();
        let wire = || row["wire"].as_str().unwrap();
        let result = match row["kind"].as_str().unwrap() {
            "extend" => as_row(&range(&row["range"]).extend(
                num(&row["from"]),
                num(&row["to"]),
                assoc(&row["assoc"]),
            )),
            "equals" => {
                let left = range(&row["a"]);
                let right = range(&row["b"]);
                let a = EditorSelection::new(vec![left], 0).unwrap();
                let b = EditorSelection::new(vec![right], 0).unwrap();
                json!([
                    left.equals(&right, false),
                    left.equals(&right, true),
                    a.equals(&b, false),
                    a.equals(&b, true)
                ])
            }
            "selection" => {
                let ranges = row["ranges"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(range)
                    .collect();
                let selection = EditorSelection::new(ranges, num(&row["main"])).unwrap();
                let main = selection.main();
                let range_wire = row["rangeWire"].as_str().unwrap();
                assert_eq!(selection.to_json(), wire(), "{name}");
                assert_eq!(main.to_json(), range_wire, "{name}");
                assert_eq!(
                    SelectionRange::from_json(range_wire).unwrap(),
                    SelectionRange::new(main.anchor(), main.head()),
                    "{name}"
                );
                let result = match row["op"].as_str().unwrap() {
                    "add" => {
                        selection.add_range(range(&row["range"]), row["extra"].as_bool().unwrap())
                    }
                    "replace" => selection
                        .replace_range(
                            range(&row["range"]),
                            serde_json::from_value(row["extra"].clone()).unwrap(),
                        )
                        .unwrap(),
                    "single" => selection.into_single(),
                    "json" => EditorSelection::from_json(wire()).unwrap(),
                    _ => unreachable!(),
                };
                summary(&result)
            }
            "restore" => {
                let selection = EditorSelection::from_json(wire()).unwrap();
                assert_eq!(selection.to_json(), wire(), "{name}");
                summary(&selection)
            }
            _ => unreachable!(),
        };
        assert_eq!(result, row["result"], "{name}");
    }
}

#[test]
fn history_deduplicates_selection_updates_using_goal_column_not_association() {
    let row = rows().find(|row| row["kind"] == "history").unwrap();
    let source = Text::from_lines(&[&[65, 0xd83d, 0xde00, 66]]).unwrap();
    let insert = Text::from_lines(&[&[120]]).unwrap();
    let changes = ChangeSet::of(source.len(), [Change::new(2..2, insert)]).unwrap();
    let initial = EditorState::new(source, EditorSelection::single(2, 2)).unwrap();
    let mut history = History::new(initial);
    let select = |goal, assoc| {
        EditorSelection::new(
            vec![EditorSelection::cursor(2, assoc, Some(1), Some(goal))],
            0,
        )
        .unwrap()
    };
    history
        .update(&changes, Some(select(1.0, Some(Assoc::Before))), true)
        .unwrap();
    let empty = ChangeSet::of(history.state().text().len(), []).unwrap();
    for (update, expected) in row["updates"]
        .as_array()
        .unwrap()
        .iter()
        .zip(row["fields"].as_array().unwrap())
    {
        let selection = select(update[0].as_f64().unwrap(), assoc(&update[1]));
        history.update(&empty, Some(selection), true).unwrap();
        assert_eq!(
            history.to_json(),
            expected.as_str().unwrap(),
            "update {update}"
        );
    }
    history.undo().unwrap().unwrap();
    history.redo().unwrap().unwrap();
    assert_eq!(history.state().selection().main().goal_column(), Some(1.0));
}

#[test]
fn wire_shape_and_structural_equality_remain_checked() {
    let range = |goal| EditorSelection::cursor(2, None, None, Some(goal));
    assert!(range(-0.0).equals(&range(0.0), true));
    assert_ne!(range(-0.0), range(0.0));
    assert!(!range(f64::NAN).equals(&range(f64::NAN), false));
    let selection = EditorSelection::single(0, 0);
    assert_eq!(
        selection.replace_range(range(4.0), Some(1)),
        Err(EditError::InvalidSelection)
    );
    assert!(EditorSelection::from_json(r#"{"ranges":[],"main":0}"#).is_err());
    assert!(SelectionRange::from_json(r#"{"anchor":0,"head":-1}"#).is_err());
}
