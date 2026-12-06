//! Replay plaintext deletion widgets from pinned @codemirror/merge 6.13.0.

use std::sync::Arc;

use codemirror_merge::{
    DiffConfig, Side, Utf16MergeDeletedBlock, Utf16UnifiedMergeDeletionState,
    original_doc_change_effect_utf16, unified_merge_deleted_block_utf16,
    unified_merge_expanded_deleted_block_utf16, unified_merge_state_utf16,
    unified_merge_view_utf16,
};
use codemirror_state::utf16::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, PHRASES, StateConfig,
    Text, TextInput, TransactionChanges, TransactionSpec,
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/merge_deleted_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn text(lines: Vec<Vec<u16>>) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn editor(a: &Text, b: &Text, translated: bool) -> EditorState {
    let mut config = StateConfig::new(&[13, 10], false);
    if translated {
        let mut phrase = units("open $ old rows ");
        phrase.push(0xd800);
        config = config.with_phrases(Arc::new([(units("$ more lines"), phrase)].into()));
    }
    EditorState::new_with_extensions(
        TextInput::Text(b),
        EditorSelection::single(0, 0),
        Extension::group([
            config.into(),
            unified_merge_view_utf16(a.clone(), DiffConfig::default()),
        ]),
    )
    .unwrap()
}

fn snapshot(a: &Text, block: Utf16MergeDeletedBlock, compact: bool) -> Value {
    let rows: Vec<_> = block
        .lines
        .iter()
        .map(|row| {
            let changed: Vec<_> = row.changed.iter().map(|r| [r.start, r.end]).collect();
            let text = a.slice_units(row.range.clone(), &[10]).unwrap();
            json!([row.range.start, row.range.end, text, changed])
        })
        .collect();
    let lines = if compact {
        let digest = serde_json::to_vec(&rows)
            .unwrap()
            .into_iter()
            .fold(2166136261_u32, |hash, c| {
                (hash ^ u32::from(c)).wrapping_mul(16777619)
            });
        json!({"length": rows.len(), "digest": digest})
    } else {
        json!(rows)
    };
    let mut out = json!({"at": block.at, "lines": lines});
    if let Some(gap) = block.gap {
        out["gap"] = json!({"index": gap.index, "range": [gap.range.start, gap.range.end], "label": gap.label});
    }
    out
}

#[test]
fn projects_lossless_rows_and_clips_change_spans() {
    for row in cases().filter(|row| row["name"].is_string()) {
        let a = text(serde_json::from_value(row["a"].clone()).unwrap());
        let b = text(serde_json::from_value(row["b"].clone()).unwrap());
        let state = editor(&a, &b, false);
        let merge = unified_merge_state_utf16(&state).unwrap().unwrap();
        let highlight = row["highlight"].as_bool().unwrap();
        let actual: Vec<_> = (0..merge.chunks().len())
            .map(|i| {
                let block = unified_merge_deleted_block_utf16(&state, i, highlight, false)
                    .unwrap()
                    .unwrap();
                snapshot(&a, block, false)
            })
            .collect();
        assert_eq!(json!(actual), row["blocks"], "{}", row["name"]);
        assert!(
            unified_merge_deleted_block_utf16(&state, merge.chunks().len(), highlight, false)
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn matches_folded_and_expanded_rows_for_the_stored_line_budget() {
    for row in cases().filter(|row| row["count"].is_number()) {
        let count = row["count"].as_u64().unwrap() as usize;
        let header = row["header"].as_u64().unwrap() as usize;
        let prefix = if header == 0 {
            vec![]
        } else {
            vec![vec![104; header]]
        };
        let mut deleted: Vec<_> = (0..count)
            .map(|n| {
                if n == 1000 {
                    vec![]
                } else {
                    units(&format!("old {n} 🍏"))
                }
            })
            .collect();
        if row["literals"] == true {
            deleted[0].extend(units("\r\ncontinued "));
            deleted[0].push(0xd800);
            deleted[1000] = units("\n\rhidden ");
            deleted[1000].push(0xdc00);
        }
        let a = text(
            prefix
                .iter()
                .cloned()
                .chain(deleted)
                .chain([units("tail")])
                .collect(),
        );
        let b = text(prefix.into_iter().chain([units("tail")]).collect());
        let state = editor(&a, &b, row["translated"] == true);
        let highlight = row["highlight"].as_bool().unwrap();
        for (expected, block) in [
            (
                &row["fold"],
                unified_merge_deleted_block_utf16(&state, 0, highlight, false),
            ),
            (
                &row["expanded"],
                unified_merge_expanded_deleted_block_utf16(&state, 0, highlight, false),
            ),
        ] {
            assert_eq!(
                snapshot(&a, block.unwrap().unwrap(), true),
                *expected,
                "{row}"
            );
        }
    }
}

fn edit(state: &EditorState, side: Side, change: Change) -> EditorState {
    let merge = unified_merge_state_utf16(state).unwrap().unwrap();
    let len = if side == Side::A {
        merge.original().len()
    } else {
        state.text().len()
    };
    let changes = ChangeSet::of(len, [change]).unwrap();
    let mut spec = TransactionSpec::default();
    let effects;
    if side == Side::A {
        effects = [original_doc_change_effect_utf16(state, changes.clone()).unwrap()];
        spec.effects = &effects;
    } else {
        spec.changes = Some(TransactionChanges::Prepared(&changes));
    }
    update(state, spec)
}

fn update(state: &EditorState, spec: TransactionSpec<'_>) -> EditorState {
    state
        .prepare_transaction(&[spec])
        .unwrap()
        .apply()
        .unwrap()
        .state
}

#[test]
fn expansion_follows_a_retained_chunk_and_not_an_equal_rebuild() {
    for row in cases().filter(|row| row["side"].is_string()) {
        let side = if row["side"] == "A" { Side::A } else { Side::B };
        let prefix: Vec<_> = [
            "marker dog 🐈",
            &"safe ".repeat(260),
            "local dog",
            "steady one",
            "steady two",
        ]
        .into_iter()
        .map(units)
        .collect();
        let deleted = (0..2005).map(|i| units(&format!("old {i} 🍏")));
        let a = text(
            prefix
                .iter()
                .cloned()
                .chain(deleted)
                .chain([units("tail")])
                .collect(),
        );
        let b = text(prefix.into_iter().chain([units("tail")]).collect());
        let mut state = editor(&a, &b, false);
        let start = unified_merge_state_utf16(&state).unwrap().unwrap();
        let saved = &start.chunks()[0];
        let mut widgets = Utf16UnifiedMergeDeletionState::default();
        let mut late_click = Utf16UnifiedMergeDeletionState::default();
        let mut previous = None;
        for step in row["steps"].as_array().unwrap() {
            match step["action"].as_str().unwrap() {
                "initial" => {}
                "click" => {
                    let selection = state.selection().clone();
                    assert!(widgets.expand(&state, saved).unwrap());
                    assert!(!widgets.expand(&state, saved).unwrap());
                    assert!(Arc::ptr_eq(
                        &start,
                        &unified_merge_state_utf16(&state).unwrap().unwrap()
                    ));
                    assert_eq!(state.text(), &b);
                    assert_eq!(state.selection(), &selection);
                    assert!(
                        late_click
                            .plan(&state, 0, true, false)
                            .unwrap()
                            .unwrap()
                            .gap
                            .is_some()
                    );
                }
                "selection" => {
                    state = state
                        .prepare_transaction(&[TransactionSpec {
                            selection: Some(&EditorSelection::single(1, 1)),
                            ..Default::default()
                        }])
                        .unwrap()
                        .apply()
                        .unwrap()
                        .state;
                }
                "move" => {
                    state = edit(
                        &state,
                        side,
                        Change::new(7..10, text(vec![units("lions 🦁")])),
                    );
                    let current = unified_merge_state_utf16(&state).unwrap().unwrap();
                    assert!(!late_click.expand(&state, &current.chunks()[0]).unwrap());
                    assert!(late_click.expand(&state, saved).unwrap());
                    let plan = late_click.plan(&state, 1, true, false).unwrap().unwrap();
                    assert_eq!(snapshot(current.original(), plan, true), step["widget"]);
                }
                "rebuild" => {
                    let current = unified_merge_state_utf16(&state).unwrap().unwrap();
                    let (len, insert) = if side == Side::A {
                        (current.original().len(), &a)
                    } else {
                        (state.text().len(), &b)
                    };
                    state = edit(&state, side, Change::new(0..len, insert.clone()));
                    let rebuilt = unified_merge_state_utf16(&state).unwrap().unwrap();
                    assert_eq!(saved, &rebuilt.chunks()[0]);
                    assert!(!widgets.expand(&state, saved).unwrap());
                }
                other => panic!("unknown action {other}"),
            }
            let current = unified_merge_state_utf16(&state).unwrap().unwrap();
            let index = current
                .chunks()
                .iter()
                .position(|chunk| {
                    let from = chunk.range(Side::A).start;
                    current
                        .original()
                        .slice_units(from..from + 5, &[10])
                        .is_ok_and(|s| s == units("old 0"))
                })
                .unwrap();
            let chunk = &current.chunks()[index];
            let block = widgets.plan(&state, index, true, false).unwrap().unwrap();
            assert_eq!(json!(index), step["index"]);
            assert_eq!(json!(chunk.range(Side::A).start), step["from"]);
            assert_eq!(
                json!(
                    previous
                        .as_ref()
                        .is_some_and(|old| chunk.shares_changes_with(old))
                ),
                step["same"]
            );
            assert_eq!(
                snapshot(current.original(), block, true),
                step["widget"],
                "{side:?}: {step}"
            );
            previous = Some(chunk.clone());
        }
        let inactive = EditorState::new_with_extensions(
            TextInput::Text(&b),
            EditorSelection::single(0, 0),
            Extension::default(),
        )
        .unwrap();
        assert!(widgets.plan(&inactive, 0, true, false).unwrap().is_none());
        assert!(!widgets.expand(&inactive, saved).unwrap());
    }
}

#[test]
fn retained_widget_keeps_its_gap_label_until_rebuilt() {
    let row: Value =
        serde_json::from_str(include_str!("fixtures/merge_deleted_gap_label_utf16.jsonl")).unwrap();
    let translations: [Vec<u16>; 2] = serde_json::from_value(row["translations"].clone()).unwrap();
    let phrase = |index: usize| {
        PHRASES.of(Arc::new(
            [(units("$ more lines"), translations[index].clone())].into(),
        ))
    };
    let (from, to, insert): (usize, usize, Vec<u16>) =
        serde_json::from_value(row["edit"].clone()).unwrap();
    let prefix = [
        "near dog 🐈",
        &"gap ".repeat(270),
        "steady one",
        "steady two",
    ]
    .map(units);
    let deleted = (0..2005).map(|i| units(&format!("old {i} 🍏")));
    let a = text(
        prefix
            .iter()
            .cloned()
            .chain(deleted)
            .chain([units("tail")])
            .collect(),
    );
    let b = text(prefix.into_iter().chain([units("tail")]).collect());
    let phrases = Compartment::new();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&b),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::new(&[13, 10], false).into(),
            phrases.of(phrase(0)),
            unified_merge_view_utf16(a, DiffConfig::default()),
        ]),
    )
    .unwrap();
    let mut widgets = Utf16UnifiedMergeDeletionState::default();
    let mut previous = None;
    for step in row["steps"].as_array().unwrap() {
        let action = step["action"].as_str().unwrap();
        match action {
            "initial" => {}
            "rephrase" | "clear phrases" => {
                let new = if action == "rephrase" {
                    phrase(1)
                } else {
                    Extension::default()
                };
                state = update(
                    &state,
                    TransactionSpec {
                        effects: &[phrases.reconfigure(new)],
                        ..Default::default()
                    },
                );
            }
            "select" => {
                state = update(
                    &state,
                    TransactionSpec {
                        selection: Some(&EditorSelection::single(11, 10)),
                        ..Default::default()
                    },
                );
            }
            "move draft" | "move original" => {
                let side = if action == "move draft" {
                    Side::B
                } else {
                    Side::A
                };
                state = edit(
                    &state,
                    side,
                    Change::new(from..to, text(vec![insert.clone()])),
                );
            }
            "rebuild" => {
                state = edit(
                    &state,
                    Side::B,
                    Change::new(0..state.text().len(), state.text().clone()),
                );
            }
            "expand" => assert!(widgets.expand(&state, previous.as_ref().unwrap()).unwrap()),
            _ => panic!("unknown action {action}"),
        }
        let current = unified_merge_state_utf16(&state).unwrap().unwrap();
        let (index, chunk) = current
            .chunks()
            .iter()
            .enumerate()
            .find(|(_, chunk)| {
                let start = chunk.range(Side::A).start;
                current
                    .original()
                    .slice_units(start..start + 5, &[10])
                    .is_ok_and(|s| s == units("old 0"))
            })
            .unwrap();
        let selection = state.selection().main();
        let widget = widgets.plan(&state, index, true, false).unwrap().unwrap();
        let live = unified_merge_deleted_block_utf16(&state, index, true, false)
            .unwrap()
            .unwrap();
        assert_eq!(json!(index), step["index"], "{action}");
        assert_eq!(
            json!([chunk.range(Side::A).start, widget.at]),
            step["anchors"],
            "{action}"
        );
        assert_eq!(
            json!([selection.anchor(), selection.head()]),
            step["selection"],
            "{action}"
        );
        assert_eq!(
            json!(
                previous
                    .as_ref()
                    .is_some_and(|old| chunk.shares_changes_with(old))
            ),
            step["same"],
            "{action}"
        );
        assert_eq!(
            json!(live.gap.unwrap().label),
            step["liveLabel"],
            "{action}"
        );
        assert_eq!(
            json!(widget.gap.map(|gap| gap.label)),
            step["label"],
            "{action}: retained gap label"
        );
        previous = Some(chunk.clone());
    }
}
