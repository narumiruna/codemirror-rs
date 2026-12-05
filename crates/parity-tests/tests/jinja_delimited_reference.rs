//! Compare Jinja's delimiter reference lines with the pinned CodeMirror editor.

use std::num::NonZeroUsize;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, TAB_SIZE, Text, Transaction,
    language::{
        INDENT_UNIT, IndentOptions, IndentStyle, StreamSettings, get_indentation,
        jinja::JinjaDocument,
    },
    language_data::jinja_language_extension,
};
use serde_json::Value;

const SETTINGS: StreamSettings = StreamSettings {
    tab_size: NonZeroUsize::new(8).unwrap(),
    indent_unit: 3,
};

fn open(source: &str) -> EditorState {
    EditorState::with_extensions(
        source,
        Extension::group([
            jinja_language_extension(),
            TAB_SIZE.of(SETTINGS.tab_size),
            INDENT_UNIT.of(IndentStyle::parse("   ").unwrap()),
        ]),
    )
    .unwrap()
}

fn check(doc: &JinjaDocument, state: &EditorState, snapshot: &Value, label: &str) {
    assert_eq!(doc.text(), state.text());
    assert!(!doc.is_recovered(), "{label}");
    let reference: usize = serde_json::from_value(snapshot["overrideAt"].clone()).unwrap();
    let probes: Vec<(usize, [usize; 4])> =
        serde_json::from_value(snapshot["probes"].clone()).unwrap();
    let override_indent = |at| (at == reference).then_some(7);
    for (at, [normal, split, double, overridden]) in probes {
        for (mode, options, expected) in [
            ("normal", IndentOptions::default(), normal),
            (
                "split",
                IndentOptions {
                    simulate_break: Some(at),
                    ..Default::default()
                },
                split,
            ),
            (
                "double split",
                IndentOptions {
                    simulate_break: Some(at),
                    simulate_double_break: true,
                    ..Default::default()
                },
                double,
            ),
            (
                "overridden",
                IndentOptions {
                    override_indentation: Some(&override_indent),
                    ..Default::default()
                },
                overridden,
            ),
        ] {
            let direct = doc.indentation(at, SETTINGS, options);
            let attached = get_indentation(state, at, options, None).unwrap();
            assert_eq!(
                direct, attached,
                "{label} at byte {at}, {mode}: native paths differ"
            );
            assert_eq!(direct, Some(expected), "{label} at byte {at}, {mode}");
        }
    }
}

#[test]
fn unaligned_jinja_delimiters_use_the_pinned_reference_line() {
    for line in include_str!("fixtures/jinja_delimited_reference.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let mut state = open(source);
        let doc = JinjaDocument::parse(Text::new(source));
        check(&doc, &state, &row["before"], name);
        if let Some(edit) = row.get("edit") {
            let retained = state.clone();
            let offset = |key: &str| serde_json::from_value::<usize>(edit[key].clone()).unwrap();
            let (from, to) = (offset("from"), offset("to"));
            let insert = edit["insert"].as_str().unwrap();
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            state.update(Transaction::new(changes.clone())).unwrap();
            let updated = doc.reparse(&changes).unwrap();
            let cold = JinjaDocument::parse(state.text().clone());
            check(
                &updated,
                &state,
                &edit["after"],
                &format!("{name} (edited)"),
            );
            check(
                &cold,
                &open(state.text().as_str()),
                &edit["after"],
                &format!("{name} (reopened)"),
            );
            check(
                &doc,
                &retained,
                &row["before"],
                &format!("{name} (retained)"),
            );
            let undo = ChangeSet::single(Change::new(from..from + insert.len(), &source[from..to]))
                .unwrap();
            state.update(Transaction::new(undo.clone())).unwrap();
            check(
                &updated.reparse(&undo).unwrap(),
                &state,
                &row["before"],
                &format!("{name} (reverted)"),
            );
        }
    }
}
