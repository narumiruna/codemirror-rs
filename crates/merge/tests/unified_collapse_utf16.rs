use codemirror_merge::{
    CollapseConfig, DiffConfig, Utf16UnifiedMerge, original_doc_change_effect_utf16,
    unified_merge_state_utf16, unified_merge_view_utf16, unified_merge_view_utf16_with_collapse,
};
use codemirror_state::utf16::{
    Change, ChangePermission, ChangeSet, Compartment, EditorSelection, EditorState, Extension,
    StateConfig, Text, TextInput, TransactionChanges, TransactionSpec,
};
use serde_json::{Value, json};

fn text(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn edit_set(doc: &Text, value: &Value) -> ChangeSet {
    let changes: Vec<(usize, usize, Vec<Vec<u16>>)> = if value.is_null() {
        Vec::new()
    } else {
        serde_json::from_value(value.clone()).unwrap()
    };
    ChangeSet::of(
        doc.len(),
        changes
            .into_iter()
            .map(|(from, to, insert)| Change::new(from..to, text(&insert))),
    )
    .unwrap()
}

fn check_snapshot(state: &EditorState, expected: &Value, name: &str, step: usize) {
    let merge = unified_merge_state_utf16(state).unwrap();
    let original = merge.as_ref().map(|merge| merge.original().to_lines());
    let hidden: Vec<_> = merge
        .iter()
        .flat_map(|merge| merge.collapsed_ranges())
        .map(|range| [range.start, range.end])
        .collect();
    assert_eq!(json!(hidden), expected["hidden"], "{name}, step {step}");
    assert_eq!(json!(original), expected["docs"][0], "{name}, step {step}");
    assert_eq!(
        json!(state.text().to_lines()),
        expected["docs"][1],
        "{name}, step {step}"
    );
}

#[test]
fn unified_collapse_matches_chrome_with_pinned_merge_and_view() {
    let fixture = include_str!("fixtures/merge_unified_collapse_utf16.jsonl");
    for line in fixture.lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = case["name"].as_str().unwrap();
        let [original, draft]: [Vec<Vec<u16>>; 2] =
            serde_json::from_value(case["initial"]["docs"].clone()).unwrap();
        let (original, draft) = (text(&original), text(&draft));
        let make_extension = |options: &Value| match options {
            Value::Bool(false) => unified_merge_view_utf16(original.clone(), DiffConfig::default()),
            Value::String(s) if s == "remove" => Extension::default(),
            Value::Object(_) => {
                let mut collapse = CollapseConfig::default();
                if let Some(margin) = options["margin"].as_u64() {
                    collapse.margin = margin as usize;
                }
                if let Some(min_size) = options["minSize"].as_u64() {
                    collapse.min_size = min_size as usize;
                }
                unified_merge_view_utf16_with_collapse(
                    original.clone(),
                    DiffConfig::default(),
                    collapse,
                )
            }
            _ => panic!("unexpected collapse options: {options}"),
        };
        let slot = Compartment::new();
        let mut unified = make_extension(&case["collapse"]);
        let filter = StateConfig::default().with_change_filter(|_, plan| {
            if plan.is_user_event("blocked") {
                ChangePermission::Reject
            } else {
                ChangePermission::Allow
            }
        });
        let initial = EditorState::new_with_extensions(
            TextInput::Text(&draft),
            EditorSelection::single(0, 0),
            Extension::group([slot.of(unified.clone()), filter.into()]),
        )
        .unwrap();
        check_snapshot(&initial, &case["initial"], name, 0);
        let mut current = initial.clone();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let before = unified_merge_state_utf16(&current).unwrap();
            let positions: Vec<usize> = serde_json::from_value(step["expand"].clone()).unwrap();
            let mut effects: Vec<_> = positions
                .into_iter()
                .map(Utf16UnifiedMerge::expand_effect)
                .collect();
            if step["a"].as_array().is_some_and(|edits| !edits.is_empty()) {
                let changes = edit_set(before.as_ref().unwrap().original(), &step["a"]);
                effects.push(original_doc_change_effect_utf16(&current, changes).unwrap());
            }
            if let Some(options) = step.get("reconfigure") {
                if options != "same" {
                    unified = make_extension(options);
                }
                effects.push(slot.reconfigure(unified.clone()));
            }
            let changes = edit_set(current.text(), &step["b"]);
            let edit = TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                user_event: (step["blocked"] == true).then_some("blocked"),
                ..Default::default()
            };
            let specs = if step["merged"] == true {
                vec![
                    TransactionSpec {
                        effects: &effects,
                        ..Default::default()
                    },
                    edit,
                ]
            } else {
                vec![TransactionSpec {
                    effects: &effects,
                    ..edit
                }]
            };
            current = current
                .prepare_transaction(&specs)
                .unwrap()
                .apply()
                .unwrap()
                .state;
            check_snapshot(&current, step, name, index + 1);
        }
        check_snapshot(&initial, &case["initial"], name, 0);
    }
}

#[test]
fn unified_collapse_maps_by_rangeset_chunk_coverage() {
    // Merge 6.13.0: a strict cover drops the whole RangeSet chunk. An edit
    // at its edges, or a cover of just one member, still maps the range.
    for line in include_str!("fixtures/merge_unified_collapse_storage_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let docs: [Vec<Vec<u16>>; 2] = serde_json::from_value(row["input"].clone()).unwrap();
        let [original, draft] = &docs.map(|units| text(&units));
        let [from, to]: [usize; 2] = serde_json::from_value(row["deleted"].clone()).unwrap();
        let start = EditorState::new_with_extensions(
            TextInput::Text(draft),
            EditorSelection::single(0, 0),
            unified_merge_view_utf16_with_collapse(
                original.clone(),
                DiffConfig::default(),
                CollapseConfig {
                    margin: 1,
                    min_size: 1,
                },
            ),
        )
        .unwrap();
        let before = json!({"docs": row["input"], "hidden": row["before"]});
        check_snapshot(&start, &before, name, 0);
        let changes = ChangeSet::of(draft.len(), [Change::new(from..to, Text::default())]).unwrap();
        let result = start
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                effects: &[original_doc_change_effect_utf16(&start, changes.clone()).unwrap()],
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        check_snapshot(
            &result,
            &json!({"docs": row["output"], "hidden": row["after"]}),
            name,
            1,
        );
        check_snapshot(&start, &before, name, 0);
    }
}
