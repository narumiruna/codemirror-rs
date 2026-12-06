//! Replay the gutter DOM separately from the blocks measured by Chromium.

use codemirror_merge::{
    CollapseConfig, DiffConfig, UnifiedMergeGutterKind, Utf16MergeGutterBlock,
    Utf16MergeGutterBlockKind, Utf16MergeGutterGeometry, Utf16UnifiedMerge,
    Utf16UnifiedMergeDeletionState, accept_chunk_utf16, unified_merge_measured_gutter_utf16,
    unified_merge_state_utf16, unified_merge_view_utf16, unified_merge_view_utf16_with_collapse,
};
use codemirror_state::{
    EditError,
    utf16::{
        ChangeSpec, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, from_value};

fn text(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn index(value: &Value) -> usize {
    from_value(value.clone()).unwrap()
}

fn apply(state: &EditorState, spec: TransactionSpec<'_>) -> EditorState {
    state
        .prepare_transaction(&[spec])
        .unwrap()
        .apply()
        .unwrap()
        .state
}

fn role(kind: UnifiedMergeGutterKind) -> &'static str {
    match kind {
        UnifiedMergeGutterKind::DeletedBlock => "deleted-block",
        UnifiedMergeGutterKind::ChangedLine => "changed-line",
        UnifiedMergeGutterKind::InlineChangedLine => "inline-changed-line",
    }
}

#[test]
fn pinned_measured_gutter_tracks_collapse_gap_and_accepted_edits() {
    let mut differences = Vec::new();
    for line in include_str!("fixtures/merge_measured_gutter_utf16.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = case["name"].as_str().unwrap();
        let mut original: Vec<Vec<u16>> = from_value(case["a"].clone()).unwrap();
        if let Some(count) = case.get("oldRows") {
            original.splice(
                1..1,
                (0..index(count)).map(|i| format!("old {i} 😀").encode_utf16().collect()),
            );
        }
        let original = text(&original);
        let draft = text(&from_value::<Vec<Vec<u16>>>(case["b"].clone()).unwrap());
        let options = &case["options"];
        let allow_inline = options["allowInlineDiffs"] == true;
        let extension = match options.get("collapseUnchanged") {
            Some(config) => unified_merge_view_utf16_with_collapse(
                original,
                DiffConfig::default(),
                CollapseConfig {
                    margin: index(&config["margin"]),
                    min_size: index(&config["minSize"]),
                },
            ),
            None => unified_merge_view_utf16(original, DiffConfig::default()),
        };
        let mut state = EditorState::new_with_extensions(
            TextInput::Text(&draft),
            EditorSelection::single(0, 0),
            Extension::group([StateConfig::new(&[13, 10], false).into(), extension]),
        )
        .unwrap();
        let mut deletions = Utf16UnifiedMergeDeletionState::default();
        for step in case["steps"].as_array().unwrap() {
            let action = &step["action"];
            match action["kind"].as_str().unwrap() {
                "initial" => {}
                "expand" => {
                    let at = index(&action["at"]);
                    assert!(
                        unified_merge_state_utf16(&state)
                            .unwrap()
                            .unwrap()
                            .collapsed_ranges()
                            .iter()
                            .any(|range| range.start == at)
                    );
                    state = apply(
                        &state,
                        TransactionSpec {
                            effects: &[Utf16UnifiedMerge::expand_effect(at)],
                            ..Default::default()
                        },
                    );
                }
                "accept" => {
                    let plan = accept_chunk_utf16(&state, Some(index(&action["at"])))
                        .unwrap()
                        .unwrap();
                    state = apply(&state, plan.as_spec());
                }
                "edit" => {
                    let at = index(&action["at"]);
                    let unit: u16 = from_value(action["unit"].clone()).unwrap();
                    let edits = [ChangeSpec {
                        range: at..at + 1,
                        insert: TextInput::Units(&[unit]),
                    }];
                    state = apply(
                        &state,
                        TransactionSpec {
                            changes: Some(TransactionChanges::Specs(&edits)),
                            ..Default::default()
                        },
                    );
                }
                "open-gap" => {
                    let merge = unified_merge_state_utf16(&state).unwrap().unwrap();
                    let has_gap = |deletions: &mut Utf16UnifiedMergeDeletionState| {
                        deletions
                            .plan(&state, 0, true, allow_inline)
                            .unwrap()
                            .unwrap()
                            .gap
                            .is_some()
                    };
                    assert!(has_gap(&mut deletions));
                    assert!(deletions.expand(&state, &merge.chunks()[0]).unwrap());
                    assert!(!has_gap(&mut deletions));
                }
                kind => panic!("unexpected action: {kind}"),
            }
            let [from, to]: [usize; 2] = from_value(step["viewport"].clone()).unwrap();
            let geometry: Vec<(String, usize, f64, f64)> =
                from_value(step["geometry"].clone()).unwrap();
            let blocks: Vec<_> = geometry
                .into_iter()
                .map(|(kind, position, top, height)| Utf16MergeGutterBlock {
                    kind: match kind.as_str() {
                        "deletion" => Utf16MergeGutterBlockKind::DeletionWidget,
                        "text" => Utf16MergeGutterBlockKind::Text,
                        _ => panic!("unexpected block type: {kind}"),
                    },
                    position,
                    top,
                    height,
                })
                .collect();
            let scale = step["scale"].as_f64().unwrap();
            let geometry = Utf16MergeGutterGeometry {
                viewport: from..to,
                top_padding: step["padding"].as_f64().unwrap(),
                blocks: &blocks,
            };
            let actual: Vec<_> =
                unified_merge_measured_gutter_utf16(&state, geometry, allow_inline)
                    .unwrap()
                    .unwrap()
                    .into_iter()
                    .map(|row| {
                        (
                            role(row.marker.kind).to_owned(),
                            row.height / scale,
                            row.above / scale,
                        )
                    })
                    .collect();
            let expected: Vec<(String, f64, f64)> = from_value(step["gutter"].clone()).unwrap();
            if actual != expected {
                differences.push(format!(
                    "{name}, {action}: got {actual:?}, expected {expected:?}"
                ));
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn measured_gutter_requires_valid_geometry_for_the_current_draft() {
    let original = text(&[vec![0xd83d, 0xde00]]);
    let draft = text(&[vec![0xd800, 0xdc00]]);
    let selection = EditorSelection::single(0, 0);
    let plain = EditorState::new(draft.clone(), selection.clone()).unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&draft),
        selection,
        unified_merge_view_utf16(original, DiffConfig::default()),
    )
    .unwrap();
    let block = Utf16MergeGutterBlock {
        kind: Utf16MergeGutterBlockKind::Text,
        position: 1, // A split text block can start inside a surrogate pair.
        top: 7.5,
        height: 12.5,
    };
    let geometry = Utf16MergeGutterGeometry {
        viewport: 0..2,
        top_padding: 4.0,
        blocks: &[block],
    };
    assert_eq!(
        unified_merge_measured_gutter_utf16(&plain, geometry.clone(), false),
        Ok(None)
    );
    // No widget or text block at the actual marker anchor was laid out.
    assert_eq!(
        unified_merge_measured_gutter_utf16(&state, geometry.clone(), false),
        Ok(Some(Vec::new()))
    );
    for invalid in [
        Utf16MergeGutterBlock {
            position: 3,
            ..block
        },
        Utf16MergeGutterBlock {
            top: f64::NAN,
            ..block
        },
        Utf16MergeGutterBlock {
            height: -1.0,
            ..block
        },
    ] {
        assert_eq!(
            unified_merge_measured_gutter_utf16(
                &state,
                Utf16MergeGutterGeometry {
                    blocks: &[invalid],
                    ..geometry.clone()
                },
                false
            ),
            Err(EditError::InvalidRange)
        );
    }
    assert_eq!(
        unified_merge_measured_gutter_utf16(
            &state,
            Utf16MergeGutterGeometry {
                viewport: 0..3,
                ..geometry.clone()
            },
            false
        ),
        Err(EditError::InvalidRange)
    );
    assert_eq!(
        unified_merge_measured_gutter_utf16(
            &state,
            Utf16MergeGutterGeometry {
                top_padding: f64::INFINITY,
                ..geometry
            },
            false
        ),
        Err(EditError::InvalidRange)
    );
}
