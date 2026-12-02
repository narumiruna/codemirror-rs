use std::ops::Range;

use codemirror_state::{
    Assoc, EditError,
    utf16::{
        ChangeSet, ChangeSpec, EditorSelection, EditorState, SelectionRange, StateConfig, Text,
        TextInput, TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn number(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn text(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn selection(value: &Value) -> EditorSelection {
    let ranges: Vec<[usize; 2]> = serde_json::from_value(value["ranges"].clone()).unwrap();
    EditorSelection::new(
        ranges
            .into_iter()
            .map(|[a, b]| SelectionRange::new(a, b))
            .collect(),
        number(&value["main"]),
    )
    .unwrap()
}

fn describe(value: &EditorSelection) -> Value {
    let ranges: Vec<_> = value
        .ranges()
        .iter()
        .map(|r| {
            let assoc = match r.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            };
            json!([r.anchor(), r.head(), r.from(), r.to(), assoc])
        })
        .collect();
    json!({"main":value.main_index(), "ranges":ranges})
}

enum Insert {
    Raw(Vec<u16>),
    Structured(Text),
}

struct SpecInput {
    edits: Vec<(Range<usize>, Insert)>,
    prepared: Option<ChangeSet>,
    selection: Option<EditorSelection>,
    sequential: bool,
    scroll: bool,
}

impl SpecInput {
    fn new(value: &Value) -> Self {
        let edits = value["edits"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|edit| {
                let range = number(&edit["from"])..number(&edit["to"]);
                let insert = &edit["insert"];
                (
                    range,
                    if insert["raw"].is_null() {
                        Insert::Structured(text(&insert["lines"]))
                    } else {
                        Insert::Raw(units(&insert["raw"]))
                    },
                )
            })
            .collect();
        Self {
            edits,
            prepared: value["wire"]
                .as_str()
                .map(|wire| ChangeSet::from_json(wire).unwrap()),
            selection: (!value["selection"].is_null()).then(|| selection(&value["selection"])),
            sequential: value["seq"] == true,
            scroll: value["scroll"] == true,
        }
    }

    fn listed(&self) -> Vec<ChangeSpec<'_>> {
        self.edits
            .iter()
            .map(|(range, insert)| ChangeSpec {
                range: range.clone(),
                insert: match insert {
                    Insert::Raw(units) => TextInput::Units(units),
                    Insert::Structured(text) => TextInput::Text(text),
                },
            })
            .collect()
    }
}

#[test]
fn transaction_specs_match_the_pinned_unit_replay() {
    for row in include_str!("fixtures/utf16_transaction_specs.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = text(&row["lines"]);
        let config = StateConfig::new(
            &units(&row["separator"]),
            row["multiple"].as_bool().unwrap(),
        );
        let state = EditorState::new_with_config(
            TextInput::Text(&source),
            selection(&row["initial"]),
            config,
        )
        .unwrap();
        let inputs: Vec<_> = row["specs"]
            .as_array()
            .unwrap()
            .iter()
            .map(SpecInput::new)
            .collect();
        let edits: Vec<_> = inputs.iter().map(SpecInput::listed).collect();
        let specs: Vec<_> = inputs
            .iter()
            .zip(&edits)
            .map(|(input, edits)| TransactionSpec {
                changes: Some(match &input.prepared {
                    Some(prepared) => TransactionChanges::Prepared(prepared),
                    None => TransactionChanges::Specs(edits),
                }),
                selection: input.selection.as_ref(),
                sequential: input.sequential,
                scroll_into_view: input.scroll,
                ..TransactionSpec::default()
            })
            .collect();
        let plan = state.resolve_transaction(&specs).unwrap();
        assert_eq!(
            plan.changes.to_json(),
            row["wire"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            plan.scroll_into_view,
            row["scroll"].as_bool().unwrap(),
            "{name}"
        );
        assert_eq!(
            plan.selection.as_ref().map_or(Value::Null, describe),
            row["explicit"],
            "{name}"
        );
        let applied = plan.apply(&state).unwrap();
        assert_eq!(
            applied.inverse.to_json(),
            row["inverse"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(applied.state.text(), &text(&row["doc"]), "{name}");
        assert_eq!(describe(applied.state.selection()), row["final"], "{name}");
        let restored = applied
            .state
            .update(&applied.inverse, Some(state.selection().clone()))
            .unwrap();
        assert_eq!(restored.state, state, "{name}: restore");
    }
}

#[test]
fn bad_prepared_lengths_and_final_selections_do_not_change_the_state() {
    let source = Text::from_lines(&[&[0xd83d, 0xde00]]).unwrap();
    let state = EditorState::new(source.clone(), EditorSelection::single(1, 1)).unwrap();
    let wrong = ChangeSet::of(1, []).unwrap();
    let flags = TransactionSpec::default();
    assert!(matches!(
        state.resolve_transaction(&[
            flags,
            TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&wrong)),
                sequential: true,
                ..flags
            }
        ]),
        Err(EditError::MismatchedLength)
    ));
    let outside = EditorSelection::single(state.text().len() + 1, state.text().len() + 1);
    assert!(matches!(
        state.resolve_transaction(&[TransactionSpec {
            selection: Some(&outside),
            ..flags
        }]),
        Err(EditError::InvalidSelection)
    ));
    assert_eq!(state.text(), &source);
    assert_eq!(state.selection(), &EditorSelection::single(1, 1));
}
