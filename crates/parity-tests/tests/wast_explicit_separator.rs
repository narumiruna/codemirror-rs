use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{IndentOptions, StreamSettings, fold::foldable_in_state, get_indentation},
    language_data::{NativeSyntax, attached_language_snapshot, wast_language},
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/wast_explicit_separator.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
}

fn separator(value: &Value) -> Extension {
    value.as_str().map_or_else(Extension::default, |separator| {
        LINE_SEPARATOR.of(separator.to_owned())
    })
}

fn verify(state: &EditorState, expected: &Value, label: &str) {
    assert_eq!(json!(state.text().as_str()), expected["source"], "{label}");
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Wast(doc) = snapshot.syntax() else {
        panic!("expected attached WAST");
    };
    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| {
            let range = node.range();
            (node.kind().name(), range.start, range.end)
        })
        .collect();
    assert_eq!(json!(nodes), expected["nodes"], "{label}: syntax tree");
    type Line = (usize, usize, Option<usize>, Option<[usize; 2]>);
    let lines: Vec<Line> = serde_json::from_value(expected["lines"].clone()).unwrap();
    assert_eq!(doc.syntax_lines().line_count(), lines.len(), "{label}");
    for (index, (from, to, indent, fold)) in lines.into_iter().enumerate() {
        assert_eq!(doc.syntax_lines().line(index + 1).unwrap().range, from..to);
        let options = IndentOptions::default();
        assert_eq!(
            get_indentation(state, from, options, None).unwrap(),
            indent,
            "{label}: attached indent at {from}"
        );
        assert_eq!(
            doc.indentation(from, StreamSettings::default(), options),
            indent,
            "{label}: snapshot indent at {from}"
        );
        assert_eq!(
            foldable_in_state(state, from, to),
            fold.map(|[start, end]| start..end),
            "{label}: fold at {from}"
        );
    }
}

#[test]
fn synchronous_wast_keeps_content_cr_before_and_after_an_edit() {
    for row in cases() {
        let name = row["name"].as_str().unwrap();
        for strict in [false, true] {
            let label = format!("{name}, strict={strict}");
            let language = wast_language().configure(Some(strict), None);
            let original = EditorState::with_extensions(
                row["before"]["source"].as_str().unwrap(),
                Extension::group([language.extension(), separator(&row["separator"])]),
            )
            .unwrap();
            verify(&original, &row["before"], &label);
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(row["change"].clone()).unwrap();
            let mut edited = original.clone();
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            edited.update(Transaction::new(changes)).unwrap();
            verify(&edited, &row["after"], &label);
            verify(&original, &row["before"], &label);
        }
    }
}

#[test]
fn switching_wast_line_policy_rebuilds_the_current_snapshot() {
    let mut cases = cases();
    let default = cases.next().unwrap();
    let explicit = cases.next().unwrap();
    let slot = Compartment::new();
    let original = EditorState::with_extensions(
        default["before"]["source"].as_str().unwrap(),
        Extension::group([wast_language().extension(), slot.of(Extension::default())]),
    )
    .unwrap();
    let mut current = original.clone();
    current
        .update(
            Transaction::default()
                .with_effects([slot.reconfigure(separator(&explicit["separator"]))]),
        )
        .unwrap();
    verify(&current, &explicit["before"], "explicit separator");
    verify(&original, &default["before"], "retained default separator");
    current
        .update(Transaction::default().with_effects([slot.reconfigure(Extension::default())]))
        .unwrap();
    verify(&current, &default["before"], "restored default separator");
}
