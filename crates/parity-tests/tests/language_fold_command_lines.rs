use std::{
    ops::Range,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, SelectionRange,
    Transaction,
    language::fold::{
        FoldCommand, code_folding, fold_all, fold_code, fold_effect, fold_service, folded_ranges,
        unfold_all, unfold_code, unfold_effect,
    },
    line_projection::editor_line_extension,
    view::ANNOUNCE,
};
use serde_json::{Value, json};

#[test]
fn selected_folding_uses_logical_lines() {
    replay(&["mixed selected", "CRLF selected"]);
}

#[test]
fn fold_all_uses_logical_lines_and_skips_already_folded_blocks() {
    replay(&["mixed all", "LF all"]);
}

#[test]
fn unfold_code_announces_logical_lines_for_preexisting_folds() {
    replay(&["mixed unfold"]);
}

fn replay(cases: &[&str]) {
    for line in include_str!("fixtures/language_fold_command_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        if cases.contains(&name) {
            check_case(&row, name, false);
            check_case(&row, name, true);
        }
    }
}

fn check_case(row: &Value, name: &str, enum_command: bool) {
    let doc = row["doc"].as_str().unwrap();
    let heads: Vec<usize> = serde_json::from_value(row["heads"].clone()).unwrap();
    let rules: Vec<[[usize; 2]; 2]> = serde_json::from_value(row["rules"].clone()).unwrap();
    let initial: Vec<[usize; 2]> = serde_json::from_value(row["initial"].clone()).unwrap();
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
    let mut extensions = vec![
        editor_line_extension(),
        service,
        ALLOW_MULTIPLE_SELECTIONS.of(true),
    ];
    if !initial.is_empty() {
        extensions.push(code_folding());
    }
    let mut state = EditorState::with_extensions(doc, Extension::group(extensions)).unwrap();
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
    if !initial.is_empty() {
        state
            .update(
                Transaction::default().with_effects(
                    initial
                        .into_iter()
                        .map(|[start, end]| fold_effect().of(start..end)),
                ),
            )
            .unwrap();
    }
    for (index, step) in row["steps"].as_array().unwrap().iter().enumerate() {
        let action = step["action"].as_str().unwrap();
        let label = format!("{name} step {} ({action}, enum={enum_command})", index + 1);
        let command = match action {
            "foldCode" => FoldCommand::FoldCode,
            "foldAll" => FoldCommand::FoldAll,
            "unfoldCode" => FoldCommand::UnfoldCode,
            "unfoldAll" => FoldCommand::UnfoldAll,
            _ => panic!("unexpected action: {action}"),
        };
        let transaction = if enum_command {
            command.run(&state, no_syntax)
        } else {
            match command {
                FoldCommand::FoldCode => fold_code(&state, no_syntax),
                FoldCommand::FoldAll => fold_all(&state, no_syntax),
                FoldCommand::UnfoldCode => unfold_code(&state),
                FoldCommand::UnfoldAll => unfold_all(&state),
            }
        };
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

fn no_syntax(_: &EditorState, _: usize, _: usize) -> Option<Range<usize>> {
    None
}

#[test]
fn absent_projection_and_explicit_line_override_keep_raw_bounds() {
    let doc = "head\rbody\nend";
    let bare = EditorState::new(doc);
    let projected = EditorState::with_extensions(doc, editor_line_extension()).unwrap();
    let mut queries = Vec::new();
    assert!(
        fold_code(&bare, |_, from, to| {
            queries.push([from, to]);
            None
        })
        .is_none()
    );
    assert!(
        FoldCommand::FoldCode
            .run_on_lines(&projected, projected.text(), |_, from, to| {
                queries.push([from, to]);
                None
            })
            .is_none()
    );
    assert_eq!(queries, [[0, 9], [0, 9]]);
}
