use std::ops::Range;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Text, Transaction,
    language::{angular::AngularDocument, fold::foldable_in_state},
    language_data::angular_extension,
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/angular_template_folds.jsonl")
        .lines()
        .skip(1)
        .map(|line| serde_json::from_str(line).unwrap())
}

fn folds(text: &Text, foldable: impl Fn(usize, usize) -> Option<Range<usize>>) -> Value {
    json!(
        (1..=text.line_count())
            .map(|number| {
                let line = text.line(number).unwrap().range;
                foldable(line.start, line.end).map(|range| {
                    assert!(text.is_valid_range(range.clone()));
                    assert!((line.start..=line.end).contains(&range.start));
                    assert!(line.end < range.end);
                    [range.start, range.end]
                })
            })
            .collect::<Vec<_>>()
    )
}

fn check(doc: &AngularDocument, state: &EditorState, expected: &Value, label: &str) {
    assert_eq!(doc.text(), state.text(), "{label}");
    assert_eq!(
        folds(doc.text(), |start, end| doc.foldable(start, end)),
        *expected,
        "{label}: direct"
    );
    let attached = folds(state.text(), |start, end| {
        foldable_in_state(state, start, end)
    });
    assert_eq!(attached, *expected, "{label}: attached");
}

#[test]
fn matches_pinned_angular_template_fold_precedence() {
    for row in cases() {
        let source = row["source"].as_str().unwrap();
        let doc = AngularDocument::parse(Text::new(source));
        let state = EditorState::with_extensions(source, angular_extension()).unwrap();
        check(&doc, &state, &row["before"], row["name"].as_str().unwrap());
    }
}

#[test]
fn joining_and_splitting_the_html_opener_changes_interpolation_fold_precedence() {
    let row = cases().find(|row| row.get("edit").is_some()).unwrap();
    let source = row["source"].as_str().unwrap();
    let doc = AngularDocument::parse(Text::new(source));
    let mut state = EditorState::with_extensions(source, angular_extension()).unwrap();
    let retained = state.clone();
    let edit = &row["edit"];
    let from = serde_json::from_value::<usize>(edit["from"].clone()).unwrap();
    let to = serde_json::from_value::<usize>(edit["to"].clone()).unwrap();
    let insert = edit["insert"].as_str().unwrap();
    let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
    let updated = doc.text().replace(from..to, insert).unwrap();
    let joined = doc.reparse(&changes).unwrap();
    state.update(Transaction::new(changes)).unwrap();
    assert_eq!(state.text(), &updated);
    check(&joined, &state, &edit["after"], "after joining the opener");
    let fresh = EditorState::with_extensions(updated.as_str(), angular_extension()).unwrap();
    check(
        &AngularDocument::parse(updated),
        &fresh,
        &edit["after"],
        "fresh parse after joining the opener",
    );

    let restore =
        ChangeSet::single(Change::new(from..from + insert.len(), &source[from..to])).unwrap();
    let restored = joined.reparse(&restore).unwrap();
    state.update(Transaction::new(restore)).unwrap();
    assert_eq!(state.text().as_str(), source);
    check(
        &restored,
        &state,
        &row["before"],
        "after splitting the opener",
    );
    check(&doc, &retained, &row["before"], "retained");
}
