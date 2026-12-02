use codemirror_state::{
    Assoc, EditError, MapMode,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, RangeEdit, SelectionRange, StateConfig,
        StateEffectType, Text, TextInput,
    },
};
use serde_json::{Value, json};

fn number(field: &Value) -> usize {
    serde_json::from_value(field.clone()).unwrap()
}

fn line_units(field: &Value) -> Vec<Vec<u16>> {
    serde_json::from_value(field.clone()).unwrap()
}

fn text(field: &Value) -> Text {
    let units = line_units(field);
    Text::from_lines(&units.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

#[test]
fn unit_selection_edits_compose_like_pinned_state() {
    for row in include_str!("fixtures/utf16_range_edits.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = text(&row["lines"]);
        let pairs: Vec<[usize; 2]> = serde_json::from_value(row["selection"].clone()).unwrap();
        let ranges = pairs
            .into_iter()
            .map(|[a, b]| SelectionRange::new(a, b))
            .collect();
        let selection = EditorSelection::new(ranges, number(&row["main"])).unwrap();
        let separator: Option<Vec<u16>> = serde_json::from_value(row["separator"].clone()).unwrap();
        let config = StateConfig::new(
            separator.as_deref().unwrap_or_default(),
            row["multiple"].as_bool().unwrap(),
        );
        let state =
            EditorState::new_with_config(TextInput::Text(&source), selection, config).unwrap();
        let point = StateEffectType::with_mapping(|&(index, at), changes| {
            changes
                .map_pos(at, Assoc::Before, MapMode::TrackDel)
                .map(|mapped| (index, mapped))
        });
        let plan = if let Some(edits) = row["edits"].as_array() {
            let mut edits = edits.iter().enumerate();
            let plan = state
                .change_by_range(|_| {
                    let (index, edit) = edits.next().expect("one pinned response per selection");
                    let coords: [usize; 2] = serde_json::from_value(edit["range"].clone()).unwrap();
                    let changes = if edit["from"].is_null() {
                        ChangeSet::of(source.len(), [])?
                    } else {
                        ChangeSet::of(
                            source.len(),
                            [Change::new(
                                number(&edit["from"])..number(&edit["to"]),
                                text(&edit["insert"]),
                            )],
                        )?
                    };
                    Ok(RangeEdit {
                        changes,
                        selection: SelectionRange::new(coords[0], coords[1]),
                        effects: vec![point.of((index, coords[1]))],
                    })
                })
                .unwrap();
            assert!(edits.next().is_none());
            plan
        } else if row["structured"] == true {
            let insert = text(&row["insert"]);
            state.replace_selection(TextInput::Text(&insert)).unwrap()
        } else {
            let insert = line_units(&row["insert"]).concat();
            state.replace_selection(TextInput::Units(&insert)).unwrap()
        };
        assert_eq!(
            plan.changes.to_json(),
            row["wire"].as_str().unwrap(),
            "{name}"
        );
        let applied = plan.into_plan().apply(&state).unwrap();
        let effects: Vec<_> = applied
            .effects
            .iter()
            .map(|effect| effect.get(&point).unwrap())
            .collect();
        assert_eq!(json!(effects), row["effects"], "{name}");
        assert_eq!(applied.state.text(), &text(&row["result"]), "{name}");
        let selection = applied.state.selection();
        let ranges: Vec<_> = selection
            .ranges()
            .iter()
            .map(|r| [r.anchor(), r.head(), r.from(), r.to()])
            .collect();
        assert_eq!(
            json!({"main":selection.main_index(), "ranges":ranges}),
            row["after"],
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
fn range_edits_validate_each_plan_before_returning_an_update() {
    let text = Text::from_lines(&[&[0xd83d, 0xde00]]).unwrap();
    let state = EditorState::new(text, EditorSelection::single(1, 1)).unwrap();
    let plan = state.change_by_range(|selection| {
        Ok(RangeEdit {
            changes: ChangeSet::of(1, [])?,
            selection,
            effects: Vec::new(),
        })
    });
    assert!(matches!(plan, Err(EditError::MismatchedLength)));
    let plan = state.change_by_range(|_| {
        Ok(RangeEdit {
            changes: ChangeSet::of(2, [])?,
            selection: SelectionRange::new(0, 3),
            effects: Vec::new(),
        })
    });
    assert!(matches!(plan, Err(EditError::InvalidSelection)));
    assert_eq!(state.text().to_units(), [0xd83d, 0xde00]);
    assert_eq!(state.selection().main(), SelectionRange::new(1, 1));
}
