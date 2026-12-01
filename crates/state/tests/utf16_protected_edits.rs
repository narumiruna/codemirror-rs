use std::ops::Range;

use codemirror_state::{
    Assoc, EditError, RangeTouch,
    utf16::{ChangeSet, EditorSelection, EditorState, Text, TransactionChanges, TransactionSpec},
};
use serde_json::{Value, json};

fn text(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn selection(value: &EditorSelection) -> Value {
    let ranges: Vec<_> = value
        .ranges()
        .iter()
        .map(|r| {
            let assoc = match r.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            };
            [
                r.anchor() as i64,
                r.head() as i64,
                r.from() as i64,
                r.to() as i64,
                assoc,
            ]
        })
        .collect();
    json!({"main":value.main_index(), "ranges":ranges})
}

fn extents(iter: impl Iterator<Item = (Range<usize>, Range<usize>)>) -> Value {
    json!(
        iter.map(|(a, b)| [a.start, a.end, b.start, b.end])
            .collect::<Vec<_>>()
    )
}

#[test]
fn unit_filters_match_the_pinned_accepted_and_denied_geometry() {
    for row in include_str!("fixtures/utf16_protected_edits.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let input = ChangeSet::from_json(row["input"].as_str().unwrap()).unwrap();
        if !row["groupsOnly"].is_null() {
            assert_eq!(
                extents(input.desc().changed_range_groups()),
                row["groupsOnly"],
                "{name}"
            );
            continue;
        }
        if let Some(over) = row["over"].as_str() {
            let over = ChangeSet::from_json(over).unwrap();
            let before = row["before"] == true;
            let result = if row["forced"] == true {
                input.map_sections(over.desc(), before)
            } else {
                input.map(&over, before)
            };
            if let Some(expected) = row["wire"].as_str() {
                assert_eq!(result.unwrap().to_json(), expected, "{name}");
            } else {
                assert_eq!(result, Err(EditError::MismatchedLength), "{name}");
            }
            continue;
        }
        if !row["mapped"].is_null() {
            let empty = ChangeSet::of(input.length(), []).unwrap();
            assert_eq!(
                input.mapped_desc(empty.desc(), true).unwrap().to_json(),
                row["mapped"].as_str().unwrap(),
                "{name}"
            );
            assert_eq!(
                input.desc().map(empty.desc(), true).unwrap().to_json(),
                row["asDesc"].as_str().unwrap(),
                "{name}"
            );
            continue;
        }
        let source = text(&row["lines"]);
        let state = EditorState::new(source, EditorSelection::single(0, 0)).unwrap();
        let explicit = EditorSelection::from_json(row["explicit"].as_str().unwrap()).unwrap();
        let plan = state
            .resolve_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&input)),
                selection: Some(&explicit),
                scroll_into_view: true,
                ..Default::default()
            }])
            .unwrap();
        let accepted = if row["protection"] == false {
            plan.reject_changes().unwrap()
        } else {
            let protected: Vec<[usize; 2]> =
                serde_json::from_value(row["protection"].clone()).unwrap();
            let protected: Vec<_> = protected.into_iter().map(|[from, to]| from..to).collect();
            let (allowed, denied) = input.filter_protected(&protected).unwrap();
            assert_eq!(
                allowed.to_json(),
                row["allowed"].as_str().unwrap(),
                "{name}"
            );
            assert_eq!(denied.to_json(), row["denied"].as_str().unwrap(), "{name}");
            plan.filter_protected(&protected).unwrap()
        };
        assert_eq!(
            accepted.changes.to_json(),
            row["allowed"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            accepted.scroll_into_view,
            row["scroll"].as_bool().unwrap(),
            "{name}"
        );
        let desc = accepted.changes.desc();
        assert_eq!(extents(desc.gaps()), row["gaps"], "{name}");
        assert_eq!(extents(desc.changed_ranges()), row["individual"], "{name}");
        assert_eq!(
            extents(desc.changed_range_groups()),
            row["groups"],
            "{name}"
        );
        let touches = |range| match desc.touches_range(range) {
            RangeTouch::None => json!(false),
            RangeTouch::Touch => json!(true),
            RangeTouch::Cover => json!("cover"),
        };
        let probes: Vec<_> = (0..=desc.length())
            .map(|at| [touches(at..at), touches(at..(at + 1).min(desc.length()))])
            .collect();
        assert_eq!(json!(probes), row["touches"], "{name}");
        let applied = accepted.apply(&state).unwrap();
        assert_eq!(applied.state.text(), &text(&row["doc"]), "{name}");
        assert_eq!(
            selection(applied.state.selection()),
            row["selection"],
            "{name}"
        );
        let restored = applied
            .state
            .update(&applied.inverse, Some(state.selection().clone()))
            .unwrap();
        assert_eq!(restored.state, state, "{name}: restore");
    }
}

#[test]
fn protection_ranges_are_checked_without_editing_the_input() {
    let changes = ChangeSet::from_json(r#"[1,[1,"\ude00"],1]"#).unwrap();
    for invalid in [
        vec![Range { start: 2, end: 1 }],
        vec![Range { start: 0, end: 4 }],
        vec![2..3, 0..1],
        vec![0..2, 1..3],
    ] {
        assert_eq!(
            changes.filter_protected(&invalid),
            Err(EditError::InvalidRange)
        );
    }
    assert_eq!(changes.to_json(), r#"[1,[1,"\ude00"],1]"#);
}
