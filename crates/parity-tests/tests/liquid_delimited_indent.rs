//! Replay the pinned Liquid parser's delimiter and directive indentation.

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, TAB_SIZE, Text, Transaction,
    language::{
        INDENT_UNIT, IndentOptions, IndentStyle, StreamSettings, get_indentation,
        liquid::LiquidDocument,
    },
    language_data::liquid_language_extension,
};
use serde_json::Value;

fn open(source: &str) -> EditorState {
    EditorState::with_extensions(
        source,
        Extension::group([
            liquid_language_extension(),
            TAB_SIZE.of(8.try_into().unwrap()),
            INDENT_UNIT.of(IndentStyle::parse("   ").unwrap()),
        ]),
    )
    .unwrap()
}

fn mismatches(doc: &LiquidDocument, state: &EditorState, probes: &Value, label: &str) -> usize {
    assert_eq!(doc.text(), state.text());
    let settings = StreamSettings {
        tab_size: state.tab_size(),
        indent_unit: 3,
    };
    let probes: Vec<(usize, [Option<usize>; 4])> = serde_json::from_value(probes.clone()).unwrap();
    let override_first = |start| (start == 0).then_some(7);
    let mut failures = 0;
    for (at, [ordinary, split, double, overridden]) in probes {
        for (mode, options, expected) in [
            ("ordinary", IndentOptions::default(), ordinary),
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
                "override first line",
                IndentOptions {
                    override_indentation: Some(&override_first),
                    ..Default::default()
                },
                overridden,
            ),
        ] {
            let direct = doc.indentation(at, settings, options);
            let attached = get_indentation(state, at, options, None).unwrap();
            assert_eq!(
                direct, attached,
                "{label}, byte {at}, {mode}: native paths differ"
            );
            if attached != expected {
                eprintln!("{label}, byte {at}, {mode}: expected {expected:?}, got {attached:?}");
                failures += 1;
            }
        }
    }
    failures
}

#[test]
fn liquid_delimited_and_directive_indent_match_the_pinned_editor() {
    let mut failures = 0;
    for line in include_str!("fixtures/liquid_delimited_indent.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let mut state = open(source);
        let doc = LiquidDocument::parse(Text::new(source));
        failures += mismatches(&doc, &state, &row["before"], name);
        if let Some(edit) = row.get("edit") {
            let retained = state.clone();
            let offset = |key: &str| usize::try_from(edit[key].as_u64().unwrap()).unwrap();
            let changes = ChangeSet::single(Change::new(
                offset("from")..offset("to"),
                edit["insert"].as_str().unwrap(),
            ))
            .unwrap();
            state.update(Transaction::new(changes.clone())).unwrap();
            let reparsed = doc.reparse(&changes).unwrap();
            let cold = LiquidDocument::parse(state.text().clone());
            let reopened = open(state.text().as_str());
            let after = &edit["after"];
            failures += mismatches(&reparsed, &state, after, &format!("{name} (edited)"));
            failures += mismatches(&cold, &reopened, after, &format!("{name} (reopened)"));
            failures += mismatches(
                &doc,
                &retained,
                &row["before"],
                &format!("{name} (retained)"),
            );
        }
    }
    assert_eq!(failures, 0, "Liquid indentation mismatches");
}
