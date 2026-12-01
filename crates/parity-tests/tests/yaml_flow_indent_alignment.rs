//! YAML flow indentation can align to the last child, even when it is the closer.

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

#[derive(Default)]
struct Counts {
    checks: usize,
    failures: usize,
}

fn inspect(state: &EditorState, probes: &Value, label: &str, counts: &mut Counts) {
    let probes: Vec<(usize, u8, Option<usize>)> = serde_json::from_value(probes.clone()).unwrap();
    counts.checks += probes.len();
    for (at, mode, expected) in probes {
        let options = IndentOptions {
            simulate_break: (mode != 0).then_some(at),
            simulate_double_break: mode == 2,
            ..IndentOptions::default()
        };
        let actual = get_indentation(state, at, options, None).unwrap();
        if actual != expected {
            eprintln!("{label}, byte {at}, mode {mode}: expected {expected:?}, got {actual:?}");
            counts.failures += 1;
        }
    }
}

#[test]
fn yaml_flow_indent_alignment_matches_the_pinned_editor() {
    let mut counts = Counts::default();
    for line in include_str!("fixtures/yaml_flow_indent_alignment.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let mut state = open(row["source"].as_str().unwrap());
        inspect(&state, &row["probes"], name, &mut counts);
        if let Some(next) = row.get("next") {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(next["edit"].clone()).unwrap();
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            state.update(Transaction::new(changes)).unwrap();
            let after = next["after"].as_str().unwrap();
            assert_eq!(state.text().as_str(), after, "{name}");
            inspect(
                &state,
                &next["probes"],
                &format!("{name} (edited)"),
                &mut counts,
            );
            inspect(
                &open(after),
                &next["probes"],
                &format!("{name} (reopened)"),
                &mut counts,
            );
        }
    }
    let Counts { checks, failures } = counts;
    println!("{checks} indentation checks; {failures} mismatches");
    assert!(checks > 0);
    assert_eq!(failures, 0);
}
