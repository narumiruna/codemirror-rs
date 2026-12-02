use std::sync::{Arc, Mutex};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, SelectionRange,
    Transaction,
    language::fold::{fold_effect, fold_service, folded_ranges, toggle_fold, unfold_effect},
    line_projection::editor_line_extension,
    view::ANNOUNCE,
};
use serde_json::{Value, json};

#[test]
fn toggle_fold_matches_pinned_logical_line_bounds_and_announcements() {
    for row in include_str!("fixtures/language_toggle_fold_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let doc = row["doc"].as_str().unwrap();
        let heads: Vec<usize> = serde_json::from_value(row["heads"].clone()).unwrap();
        let rules: Vec<[[usize; 2]; 2]> = serde_json::from_value(row["rules"].clone()).unwrap();
        let queries = Arc::new(Mutex::new(Vec::new()));
        let service = fold_service({
            let queries = queries.clone();
            move |_, from, to| {
                queries.lock().unwrap().push([from, to]);
                rules
                    .iter()
                    .find(|[line, _]| *line == [from, to])
                    .map(|[_, [start, end]]| *start..*end)
            }
        });
        let mut state = EditorState::with_extensions(
            doc,
            Extension::group([
                editor_line_extension(),
                service,
                ALLOW_MULTIPLE_SELECTIONS.of(true),
            ]),
        )
        .unwrap();
        let selection = EditorSelection::new(
            heads
                .into_iter()
                .map(|head| SelectionRange::new(head, head))
                .collect(),
            0,
        )
        .unwrap();
        state
            .update(Transaction::default().with_selection(selection))
            .unwrap();
        for (index, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let label = format!("{name} step {}", index + 1);
            let transaction = toggle_fold(&state, |_, _, _| None);
            let queries = std::mem::take(&mut *queries.lock().unwrap());
            assert_eq!(json!(queries), step["queries"], "{label}");
            assert_eq!(json!(transaction.is_some()), step["handled"], "{label}");
            let mut effects = Vec::new();
            if let Some(transaction) = transaction {
                for effect in transaction.effects() {
                    if let Some(range) = effect.get(fold_effect()) {
                        effects.push(json!(["fold", [range.start, range.end]]));
                    } else if let Some(range) = effect.get(unfold_effect()) {
                        effects.push(json!(["unfold", [range.start, range.end]]));
                    } else if let Some(message) = effect.get(&ANNOUNCE) {
                        effects.push(json!(["announce", message]));
                    }
                }
                state.update(transaction).unwrap();
            }
            assert_eq!(json!(effects), step["effects"], "{label}");
            let folds: Vec<_> = folded_ranges(&state)
                .iter(0)
                .map(|fold| [fold.from, fold.to])
                .collect();
            assert_eq!(json!(folds), step["folds"], "{label}");
            let heads: Vec<_> = state
                .selection()
                .ranges()
                .iter()
                .map(|range| range.head())
                .collect();
            assert_eq!(json!(heads), step["heads"], "{label}");
            assert_eq!(state.text().as_str(), doc, "{label}");
        }
    }
}

#[test]
fn toggle_fold_keeps_raw_line_bounds_without_the_projection() {
    let state = EditorState::new("head\rbody\nend");
    let mut queries = Vec::new();
    assert!(
        toggle_fold(&state, |_, from, to| {
            queries.push([from, to]);
            None
        })
        .is_none()
    );
    assert_eq!(queries, [[0, 9]]);
}
