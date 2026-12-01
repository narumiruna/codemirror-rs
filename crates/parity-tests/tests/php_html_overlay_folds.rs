use std::ops::Range;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Text, Transaction,
    language::{fold::foldable_in_state, php::PhpDocument},
    language_data::{PhpSupportConfig, php_configured},
};
use serde_json::{Value, json};

fn folds_on_lines(text: &Text, foldable: impl Fn(usize, usize) -> Option<Range<usize>>) -> Value {
    let lines: Vec<_> = (1..=text.line_count())
        .map(|index| {
            let line = text.line(index).unwrap().range;
            foldable(line.start, line.end).map(|fold| {
                assert!(text.is_valid_range(fold.clone()));
                assert!((line.start..=line.end).contains(&fold.start));
                assert!(fold.end > line.end);
                [fold.start, fold.end]
            })
        })
        .collect();
    json!(lines)
}

fn folds(doc: &PhpDocument) -> Value {
    folds_on_lines(doc.text(), |a, b| doc.foldable(a, b))
}

#[test]
fn php_html_overlay_folds_match_pinned_editor() {
    let mut failures = Vec::new();
    for record in include_str!("fixtures/php_html_overlay_folds.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(record).unwrap();
        let doc = PhpDocument::parse(Text::new(row["source"].as_str().unwrap()));
        let mut check = |actual: Value, expected: &Value, phase: &str| {
            if &actual != expected {
                failures.push(format!(
                    "{} {phase}: got {actual}, expected {expected}",
                    row["name"]
                ));
            }
        };
        check(folds(&doc), &row["before"], "before");
        if let Some(edit) = row.get("edit") {
            let at = edit["at"].as_u64().unwrap() as usize;
            let insert = edit["insert"].as_str().unwrap();
            let change = |to, text| ChangeSet::single(Change::new(at..to, text)).unwrap();
            let edited = doc.reparse(&change(at, insert)).unwrap();
            check(folds(&edited), &edit["after"], "after");
            check(
                folds(&PhpDocument::parse(edited.text().clone())),
                &edit["after"],
                "fresh",
            );
            let repaired = edited.reparse(&change(at + insert.len(), "")).unwrap();
            check(folds(&repaired), &row["before"], "repaired");
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn attached_php_fold_follows_edit_inside_html_overlay_gap() {
    let row: Value = serde_json::from_str(
        include_str!("fixtures/php_html_overlay_folds.jsonl")
            .lines()
            .nth(1)
            .unwrap(),
    )
    .unwrap();
    let mut state = EditorState::with_extensions(
        row["source"].as_str().unwrap(),
        php_configured(PhpSupportConfig::default()),
    )
    .unwrap();
    let snapshot =
        |state: &EditorState| folds_on_lines(state.text(), |a, b| foldable_in_state(state, a, b));
    assert_eq!(snapshot(&state), row["before"]);
    let edit = &row["edit"];
    let at = edit["at"].as_u64().unwrap() as usize;
    let insert = edit["insert"].as_str().unwrap();
    let mut apply = |to, text| {
        state
            .update(Transaction::new(
                ChangeSet::single(Change::new(at..to, text)).unwrap(),
            ))
            .unwrap();
        snapshot(&state)
    };
    assert_eq!(apply(at, insert), edit["after"]);
    assert_eq!(apply(at + insert.len(), ""), row["before"]);
}
