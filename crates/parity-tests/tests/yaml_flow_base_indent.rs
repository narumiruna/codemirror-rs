//! Replay `fixtures/yaml_flow_base_indent.mjs` with the pinned npm archives.

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, Transaction,
    language::{INDENT_UNIT, IndentOptions, IndentStyle, get_indentation},
    language_data::yaml_extension,
};
use serde_json::Value;

fn open(source: &str) -> EditorState {
    EditorState::with_extensions(
        source,
        Extension::group([
            yaml_extension(),
            INDENT_UNIT.of(IndentStyle::parse("  ").unwrap()),
        ]),
    )
    .unwrap()
}

fn mismatches(state: &EditorState, probes: &Value, label: &str) -> usize {
    let probes: Vec<(usize, bool, Option<usize>)> = serde_json::from_value(probes.clone()).unwrap();
    let mut failures = 0;
    for (at, simulate, expected) in probes {
        let options = IndentOptions {
            simulate_break: simulate.then_some(at),
            ..IndentOptions::default()
        };
        let actual = get_indentation(state, at, options, None).unwrap();
        if actual != expected {
            eprintln!(
                "{label}, byte {at}, simulate={simulate}: expected {expected:?}, got {actual:?}"
            );
            failures += 1;
        }
    }
    failures
}

#[test]
fn yaml_flow_base_indent_matches_pinned_editor() {
    let mut failures = 0;
    for line in include_str!("fixtures/yaml_flow_base_indent.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let mut state = open(row["source"].as_str().unwrap());
        failures += mismatches(&state, &row["probes"], name);
        if let Some(next) = row.get("next") {
            let [from, to]: [usize; 2] = serde_json::from_value(next["edit"].clone()).unwrap();
            let changes = ChangeSet::single(Change::new(from..to, "")).unwrap();
            state.update(Transaction::new(changes)).unwrap();
            let after = next["after"].as_str().unwrap();
            assert_eq!(state.text().as_str(), after, "{name}");
            failures += mismatches(&state, &next["probes"], &format!("{name} (edited)"));
            failures += mismatches(&open(after), &next["probes"], &format!("{name} (reopened)"));
        }
    }
    assert_eq!(failures, 0, "YAML indentation mismatches");
}
