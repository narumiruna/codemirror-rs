use codemirror_merge::{
    DiffConfig, Side, Utf16Chunk, Utf16MergeSession, accept_chunk_utf16, go_to_next_chunk_utf16,
    go_to_previous_chunk_utf16, original_doc_change_effect_utf16, reject_chunk_utf16,
    unified_merge_deleted_block_utf16, unified_merge_state_utf16, unified_merge_view_utf16,
};
use codemirror_state::{
    ConfigurationError, EditError, Transaction,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionChanges, TransactionFilterResult, TransactionSpec,
    },
};
use codemirror_view::view::utf16::{EditorView, SCROLL_INTO_VIEW};
use serde_json::{Value, json};

fn text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn rows(chunks: &[Utf16Chunk]) -> Value {
    json!(
        chunks
            .iter()
            .map(|chunk| {
                let (a, b) = (chunk.range(Side::A), chunk.range(Side::B));
                let changes: Vec<_> = chunk
                    .changes()
                    .iter()
                    .map(|c| [c.a.start, c.a.end, c.b.start, c.b.end])
                    .collect();
                json!([
                    a.start,
                    a.end,
                    b.start,
                    b.end,
                    chunk.end(Side::A),
                    chunk.end(Side::B),
                    chunk.precise(),
                    changes
                ])
            })
            .collect::<Vec<_>>()
    )
}

fn edits(value: &Value, parse: impl Fn(&[u16]) -> Text, len: usize) -> ChangeSet {
    let edits: Vec<(usize, usize, Vec<u16>)> = serde_json::from_value(value.clone()).unwrap();
    ChangeSet::of(
        len,
        edits
            .into_iter()
            .map(|(from, to, units)| Change::new(from..to, parse(&units))),
    )
    .unwrap()
}

#[test]
fn accepts_and_rejects_lossless_unified_chunks_like_the_pin() {
    for line in include_str!("fixtures/merge_unified_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["steps"].is_null() {
            continue;
        }
        let (original, draft) = (text(&row["original"]), text(&row["draft"]));
        let sep: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
        let mut config = StateConfig::new(&sep, false);
        if row["deny"] == true {
            config = config.with_transaction_filter(|start, plan| {
                if plan.is_user_event("accept") || plan.is_user_event("revert") {
                    Ok(TransactionFilterResult::Transaction(
                        codemirror_state::utf16::TransactionPlan::new(ChangeSet::of(
                            start.text().len(),
                            [],
                        )?),
                    ))
                } else {
                    Ok(TransactionFilterResult::Transaction(plan))
                }
            });
        }
        let initial = EditorState::new_with_extensions(
            TextInput::Text(&draft),
            EditorSelection::single(0, 0),
            Extension::group([
                config.into(),
                unified_merge_view_utf16(original.clone(), DiffConfig::default()),
            ]),
        )
        .unwrap();
        let init_merge = unified_merge_state_utf16(&initial).unwrap().unwrap();
        assert_eq!(rows(init_merge.chunks()), row["initial"], "{}", row["name"]);
        let mut state = initial.clone();
        let mut previous = init_merge.clone();
        for step in row["steps"].as_array().unwrap() {
            let event = step["action"].as_str().unwrap();
            let pos = step["at"].as_u64().map(|v| v as usize);
            let accepted =
                match event {
                    "edit" => {
                        let a = edits(
                            &step["a"],
                            |units| Text::from_units(units).unwrap(),
                            previous.original().len(),
                        );
                        let b = edits(
                            &step["b"],
                            |units| state.to_text(units).unwrap(),
                            state.text().len(),
                        );
                        Some(state.prepare_transaction(&[TransactionSpec {
                        effects: &[original_doc_change_effect_utf16(&state, a).unwrap()],
                        changes: Some(TransactionChanges::Prepared(&b)),
                        user_event: Some("input.type"),
                        ..Default::default()
                    }]).unwrap().apply().unwrap())
                    }
                    "accept" | "reject" => {
                        let plan = if event == "accept" {
                            accept_chunk_utf16(&state, pos)
                        } else {
                            reject_chunk_utf16(&state, pos)
                        }
                        .unwrap();
                        plan.map(|plan| {
                            state
                                .prepare_transaction(&[plan.as_spec()])
                                .unwrap()
                                .apply()
                                .unwrap()
                        })
                    }
                    _ => unreachable!(),
                };
            assert_eq!(
                json!(accepted.is_some()),
                step["handled"],
                "{}: {step}",
                row["name"]
            );
            assert_eq!(
                json!(
                    accepted
                        .as_ref()
                        .and_then(|tr| tr.annotation(Transaction::user_event_annotation()))
                ),
                step["event"],
                "{step}"
            );
            assert_eq!(
                json!(accepted.as_ref().is_some_and(|tr| tr.doc_changed())),
                step["changed"],
                "{step}"
            );
            if let Some(accepted) = accepted {
                state = accepted.state;
            }
            let current = unified_merge_state_utf16(&state).unwrap().unwrap();
            assert_eq!(
                json!([current.original().to_lines(), state.text().to_lines()]),
                step["docs"],
                "{step}"
            );
            assert_eq!(rows(current.chunks()), step["chunks"], "{step}");
            let retained: Vec<_> = current
                .chunks()
                .iter()
                .map(|chunk| {
                    previous
                        .chunks()
                        .iter()
                        .position(|old| old.shares_changes_with(chunk))
                        .map_or(-1, |i| i as i32)
                })
                .collect();
            assert_eq!(json!(retained), step["retained"], "{step}");
            previous = current;
        }
        assert_eq!(init_merge.original(), &original);
        assert_eq!(initial.text(), &draft);
        assert_eq!(rows(init_merge.chunks()), row["initial"]);
    }
}

#[test]
fn mixed_original_effects_use_first_for_chunks_and_last_for_text() {
    for line in include_str!("fixtures/merge_original_effect_order_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let original = text(&json!([row["start"]]));
        let state = EditorState::new_with_extensions(
            TextInput::Text(&original),
            EditorSelection::single(0, 0),
            unified_merge_view_utf16(original.clone(), DiffConfig::default()),
        )
        .unwrap();
        let parse = |units: &[u16]| Text::from_units(units).unwrap();
        let effects: Vec<_> = row["originalEdits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|batch| {
                original_doc_change_effect_utf16(&state, edits(batch, parse, original.len()))
                    .unwrap()
            })
            .collect();
        let changes = edits(&row["draftEdits"], parse, state.text().len());
        let current = state
            .prepare_transaction(&[TransactionSpec {
                effects: &effects,
                changes: Some(TransactionChanges::Prepared(&changes)),
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        let merge = unified_merge_state_utf16(&current).unwrap().unwrap();
        assert_eq!(json!(merge.original().to_units()), row["original"], "{row}");
        assert_eq!(json!(current.text().to_units()), row["draft"], "{row}");
        assert_eq!(rows(merge.chunks()), row["chunks"], "{row}");
        for (index, chunk) in merge.chunks().iter().enumerate() {
            if chunk.end(Side::A) > merge.original().len() {
                assert_eq!(
                    unified_merge_deleted_block_utf16(&current, index, true, false),
                    Err(ConfigurationError::InvalidFieldData),
                    "the widget must not slice beyond the stored original: {row}"
                );
            }
        }

        let follow = &row["follow"];
        let original_edit = edits(&follow["originalEdits"], parse, merge.original().len());
        let draft_edit = edits(&follow["draftEdits"], parse, current.text().len());
        let effect = original_doc_change_effect_utf16(&current, original_edit).unwrap();
        let next = current
            .prepare_transaction(&[TransactionSpec {
                effects: &[effect],
                changes: Some(TransactionChanges::Prepared(&draft_edit)),
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        let updated = unified_merge_state_utf16(&next).unwrap().unwrap();
        assert_eq!(
            json!(updated.original().to_units()),
            follow["original"],
            "{row}"
        );
        assert_eq!(json!(next.text().to_units()), follow["draft"], "{row}");
        assert_eq!(rows(updated.chunks()), follow["chunks"], "{row}");
    }
}

#[test]
fn chunk_navigation_wraps_from_every_unit_and_reveals_the_changed_range() {
    for line in include_str!("fixtures/merge_unified_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let Some(probes) = row["probes"].as_array() else {
            continue;
        };
        let (original, draft) = (text(&row["original"]), text(&row["draft"]));
        for probe in probes {
            let head = probe["head"].as_u64().unwrap() as usize;
            let forward = probe["forward"] == true;
            let state = EditorState::new_with_extensions(
                TextInput::Text(&draft),
                EditorSelection::single(draft.len(), head),
                unified_merge_view_utf16(original.clone(), DiffConfig::default()),
            )
            .unwrap();
            let plan = if forward {
                go_to_next_chunk_utf16(&state)
            } else {
                go_to_previous_chunk_utf16(&state)
            }
            .unwrap();
            let other = EditorState::new_with_extensions(
                TextInput::Text(&original),
                EditorSelection::single(0, 0),
                Extension::default(),
            )
            .unwrap();
            let session = Utf16MergeSession::new(other, state.clone(), DiffConfig::default());
            let side_plan = if forward {
                session.go_to_next_chunk(Side::B)
            } else {
                session.go_to_previous_chunk(Side::B)
            }
            .unwrap();
            for plan in [plan, side_plan] {
                assert_eq!(
                    json!(plan.is_some()),
                    probe["handled"],
                    "{}: {probe}",
                    row["name"]
                );
                let Some(plan) = plan else {
                    continue;
                };
                let raw = plan.effects[0].get(&SCROLL_INTO_VIEW).unwrap().range;
                assert_eq!(
                    json!([raw.anchor(), raw.head()]),
                    probe["reveal"],
                    "{probe}"
                );
                let mut view = EditorView::new(state.clone());
                let update = view.dispatch(&[plan.as_spec()]).unwrap();
                let tx = update.transactions()[0].transaction();
                assert_eq!(
                    json!(tx.annotation(Transaction::user_event_annotation())),
                    probe["event"]
                );
                assert_eq!(json!(tx.state.selection().main().head()), probe["selected"]);
                let range = view.take_scroll_target().unwrap().range;
                let (anchor, head) = if raw.to() > draft.len() {
                    (draft.len(), draft.len())
                } else {
                    (raw.anchor(), raw.head())
                };
                assert_eq!((range.anchor(), range.head()), (anchor, head));
            }
        }
    }
}

#[test]
fn a_stale_original_effect_cannot_change_another_revision() {
    let original = Text::from_lines(&[&[0xd800, 97]]).unwrap();
    let state = || {
        EditorState::new_with_extensions(
            TextInput::Units(&[0xdc00, 98]),
            EditorSelection::single(0, 0),
            unified_merge_view_utf16(original.clone(), DiffConfig::default()),
        )
        .unwrap()
    };
    let first = state();
    let other = state();
    let changes = ChangeSet::of(
        original.len(),
        [Change::new(0..1, Text::from_lines(&[&[99]]).unwrap())],
    )
    .unwrap();
    let effects = [original_doc_change_effect_utf16(&first, changes).unwrap()];
    let spec = TransactionSpec {
        effects: &effects,
        ..Default::default()
    };
    let next = first
        .prepare_transaction(&[spec])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    for state in [&other, &next] {
        assert_eq!(
            state
                .prepare_transaction(&[spec])
                .unwrap()
                .apply()
                .unwrap_err(),
            EditError::Configuration(ConfigurationError::InvalidFieldData)
        );
    }
    assert_eq!(
        unified_merge_state_utf16(&first)
            .unwrap()
            .unwrap()
            .original(),
        &original
    );
    assert_eq!(
        unified_merge_state_utf16(&other)
            .unwrap()
            .unwrap()
            .original(),
        &original
    );
    assert_ne!(
        unified_merge_state_utf16(&next)
            .unwrap()
            .unwrap()
            .original(),
        &original
    );
}
