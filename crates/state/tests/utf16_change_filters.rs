use std::sync::{Arc, Mutex};

use codemirror_state::{
    Assoc, EditError,
    utf16::{
        ChangePermission, ChangeSet, EditorSelection, EditorState, StateConfig, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn describe(selection: &EditorSelection) -> Value {
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|range| {
            let assoc = match range.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            };
            json!([range.anchor(), range.head(), assoc])
        })
        .collect();
    json!({"main": selection.main_index(), "ranges": ranges})
}

fn decision(value: &Value) -> ChangePermission {
    match value.as_bool() {
        Some(true) => ChangePermission::Allow,
        Some(false) => ChangePermission::Reject,
        None => {
            let pairs: Vec<[usize; 2]> = serde_json::from_value(value.clone()).unwrap();
            ChangePermission::Protect(pairs.into_iter().map(|[from, to]| from..to).collect())
        }
    }
}

#[test]
fn configured_filters_match_pinned_proposals_and_accepted_edits() {
    for line in include_str!("fixtures/utf16_change_filters.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let doc = Text::from_json(row["doc"].as_str().unwrap()).unwrap();
        let initial = EditorSelection::from_json(row["initial"].as_str().unwrap()).unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut config = StateConfig::default();
        for (index, outcome) in row["decisions"].as_array().unwrap().iter().enumerate() {
            let calls = calls.clone();
            let outcome = decision(outcome);
            let expected = row["proposal"].clone();
            config = config.with_change_filter(move |start, candidate| {
                calls.lock().unwrap().push(index);
                let doc = candidate.new_doc(start).unwrap();
                let selection = candidate.new_selection(start).unwrap();
                assert_eq!(
                    json!({
                        "changes": candidate.changes.to_json(),
                        "doc": doc.to_json(),
                        "start": start.text().to_json(),
                        "explicit": candidate.selection.as_ref().map(describe),
                        "selection": describe(&selection),
                        "scroll": candidate.scroll_into_view,
                    }),
                    expected,
                );
                outcome.clone()
            });
        }
        let state = EditorState::new_with_config(TextInput::Text(&doc), initial, config).unwrap();
        let specs = row["specs"].as_array().unwrap();
        let changes: Vec<_> = specs
            .iter()
            .map(|spec| {
                spec["changes"]
                    .as_str()
                    .map(|value| ChangeSet::from_json(value).unwrap())
            })
            .collect();
        let selections: Vec<_> = specs
            .iter()
            .map(|spec| {
                spec["selection"]
                    .as_str()
                    .map(|value| EditorSelection::from_json(value).unwrap())
            })
            .collect();
        let plans: Vec<_> = specs
            .iter()
            .zip(&changes)
            .zip(&selections)
            .map(|((spec, changes), selection)| TransactionSpec {
                changes: changes.as_ref().map(TransactionChanges::Prepared),
                selection: selection.as_ref(),
                sequential: spec["sequential"] == true,
                scroll_into_view: spec["scrollIntoView"] == true,
                unfiltered: spec["filter"] == false,
                ..TransactionSpec::default()
            })
            .collect();
        let plan = state
            .resolve_transaction(&plans)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let expected = &row["result"];
        assert_eq!(plan.changes.to_json(), expected["changes"], "{name}");
        assert_eq!(
            json!(plan.selection.as_ref().map(describe)),
            expected["explicit"],
            "{name}"
        );
        assert_eq!(json!(plan.scroll_into_view), expected["scroll"], "{name}");
        let applied = plan.apply(&state).unwrap();
        assert_eq!(applied.state.text().to_json(), expected["doc"], "{name}");
        assert_eq!(
            describe(applied.state.selection()),
            expected["selection"],
            "{name}"
        );
        assert_eq!(applied.inverse.to_json(), expected["inverse"], "{name}");
        assert_eq!(json!(*calls.lock().unwrap()), row["calls"], "{name}");
        assert_eq!(
            applied.state.config(),
            state.config(),
            "{name}: keep callbacks"
        );
    }
}

#[test]
fn configured_filters_check_ranges_and_raw_updates_can_bypass_them() {
    let source = [0xd83d, 0xde00];
    let state = EditorState::new_with_config(
        TextInput::Units(&source),
        EditorSelection::single(1, 1),
        StateConfig::default()
            .with_change_filter(|_, _| ChangePermission::Protect(std::iter::once(2..3).collect())),
    )
    .unwrap();
    assert!(matches!(
        state.update_specs(&[], None),
        Err(EditError::InvalidRange)
    ));
    let raw = ChangeSet::from_json(r#"[1,[1,"x"]]"#).unwrap();
    assert_eq!(
        state.update(&raw, None).unwrap().state.text().to_json(),
        r#"["\ud83dx"]"#
    );
    assert_eq!(state.text().to_json(), r#"["😀"]"#);
}
