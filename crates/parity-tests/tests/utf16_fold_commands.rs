use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditError,
    utf16::{
        EditorSelection, EditorState, Extension, PhraseMap, SelectionRange, StateConfig, Text,
        TextInput, TransactionSpec,
        language::{
            FoldCommand, fold_effect, fold_keymap, fold_service, fold_state, toggle_fold,
            unfold_effect,
        },
        view::{ANNOUNCE, EditorView},
    },
};
use serde_json::{Value, json};

fn selection(positions: &Value) -> EditorSelection {
    let positions: Vec<usize> = serde_json::from_value(positions.clone()).unwrap();
    EditorSelection::new(
        positions
            .into_iter()
            .map(|p| SelectionRange::new(p, p))
            .collect(),
        0,
    )
    .unwrap()
}

#[test]
fn lossless_fold_commands_match_pinned_dispatch_and_geometry_queries() {
    let mut rows = include_str!("fixtures/utf16_fold_commands.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap());
    let initial = rows.next().unwrap();
    let bindings = fold_keymap().map(|binding| (binding.key, binding.mac));
    assert_eq!(json!(bindings), initial["bindings"]);
    let lines: Vec<Vec<u16>> = serde_json::from_value(initial["lines"].clone()).unwrap();
    let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let phrases: Vec<(String, Vec<u16>)> =
        serde_json::from_value(initial["phrases"].clone()).unwrap();
    let phrases: PhraseMap = phrases
        .into_iter()
        .map(|(key, value)| (key.encode_utf16().collect(), value))
        .collect();
    let probes = Arc::new(Mutex::new(Vec::new()));
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::new(
            [2, 3, 21]
                .map(|head| SelectionRange::new(head, head))
                .into(),
            0,
        )
        .unwrap(),
        Extension::group([
            StateConfig::new(&[], true)
                .with_phrases(Arc::new(phrases))
                .into(),
            fold_service({
                let probes = probes.clone();
                move |_, line| {
                    probes.lock().unwrap().push([line.start, line.end]);
                    match line.start {
                        0 => Some(2..13),
                        14 => Some(16..26),
                        _ => None,
                    }
                }
            }),
        ]),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    for row in rows {
        let name = row["name"].as_str().unwrap();
        if !row["select"].is_null() {
            view.dispatch(&[TransactionSpec {
                selection: Some(&selection(&row["select"])),
                ..Default::default()
            }])
            .unwrap();
        }
        assert_eq!(view.state().selection(), &selection(&row["chosen"]));
        let blocks: Vec<[usize; 2]> = serde_json::from_value(row["blocks"].clone()).unwrap();
        let mut lookups = Vec::new();
        let geometry = |pos| {
            lookups.push(pos);
            blocks
                .iter()
                .find(|&&[from, to]| from <= pos && pos <= to)
                .map(|&[from, to]| from..to)
        };
        let action = match name {
            "fold-code" | "fold-second" => Some(FoldCommand::FoldCode),
            "unfold-code" | "unfold-empty" => Some(FoldCommand::UnfoldCode),
            "fold-all" => Some(FoldCommand::FoldAll),
            "unfold-all" => Some(FoldCommand::UnfoldAll),
            "toggle-container" | "toggle-at-empty-eof" => None,
            _ => panic!("unknown fold command {name}"),
        };
        let plan = match action {
            Some(action) => action.plan_utf16(view.state(), geometry),
            None => toggle_fold(view.state(), geometry),
        }
        .unwrap();
        assert_eq!(json!(lookups), row["lookups"], "{name}");
        assert_eq!(
            json!(std::mem::take(&mut *probes.lock().unwrap())),
            row["probes"],
            "{name}"
        );
        assert_eq!(json!(plan.is_some()), row["accepted"], "{name}");
        if let Some(plan) = plan {
            let effects: Vec<_> = plan
                .effects
                .iter()
                .map(|effect| {
                    if let Some(range) = effect.get(fold_effect()) {
                        json!(["fold", range.start, range.end])
                    } else if let Some(range) = effect.get(unfold_effect()) {
                        json!(["unfold", range.start, range.end])
                    } else if let Some(units) = effect.get(&ANNOUNCE) {
                        json!(["announce", units])
                    } else {
                        json!(["install"])
                    }
                })
                .collect();
            assert_eq!(json!(effects), row["effects"], "{name}");
            view.dispatch(&[plan.as_spec()]).unwrap();
        }
        let folds = view
            .state()
            .context()
            .field(fold_state())
            .unwrap()
            .map(|ranges| {
                let mut endpoints = Vec::new();
                ranges.between(0, doc.len(), |range| {
                    endpoints.extend([range.from, range.to]);
                    true
                });
                endpoints
            });
        assert_eq!(json!(folds), row["folds"], "{name}");
        assert_eq!(view.state().selection(), &selection(&row["final"]));
        assert_eq!(view.state().text(), &doc);
    }
}

#[test]
fn invalid_fold_command_geometry_does_not_produce_a_plan() {
    let doc = Text::from_lines(&[&[0xd83d, 0xde00, 0xdc00]]).unwrap();
    let state = EditorState::new(doc, EditorSelection::single(1, 1)).unwrap();
    for invalid in [None, Some(2..2), Some(0..4)] {
        let result = FoldCommand::FoldCode.plan_utf16(&state, |_| invalid.clone());
        assert_eq!(result.unwrap_err(), EditError::InvalidRange);
    }
}
