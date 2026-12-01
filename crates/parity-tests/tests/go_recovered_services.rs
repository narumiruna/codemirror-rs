//! Replay completion and indentation after Go syntax errors and repairs.
//! `fixtures/go_recovered_services.mjs` uses SHA-512 verified npm packages.

use std::num::NonZeroUsize;

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, TAB_SIZE, Transaction,
    language::{INDENT_UNIT, IndentOptions, IndentStyle, get_indentation},
    language_data::{GoCompletionSource, NativeSyntax, attached_language_snapshot, go_extension},
};
use serde_json::{Value, json};

#[test]
fn go_services_match_lezer_after_edits_and_repairs() {
    let open = |source: &str| {
        EditorState::with_extensions(
            source,
            Extension::group([
                go_extension(),
                TAB_SIZE.of(NonZeroUsize::new(8).unwrap()),
                INDENT_UNIT.of(IndentStyle::parse("    ").unwrap()),
            ]),
        )
        .unwrap()
    };
    let mut state = open("");
    for line in include_str!("fixtures/go_recovered_services.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if let Some(source) = row["source"].as_str() {
            state = open(source);
        } else {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(row["change"].clone()).unwrap();
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            state.update(Transaction::new(changes)).unwrap();
        }
        check(&state, &row, "edited");
        check(&open(state.text().as_str()), &row, "fresh");
    }
}

fn check(state: &EditorState, row: &Value, parse: &str) {
    let name = row["name"].as_str().unwrap();
    let pos = serde_json::from_value(row["pos"].clone()).unwrap();
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Go(doc) = snapshot.syntax() else {
        panic!("expected Go syntax");
    };
    assert_eq!(
        doc.is_recovered(),
        row["recovered"].as_bool().unwrap(),
        "{name}: {parse}"
    );
    if row["completion"].is_array() {
        let [fixed, local]: [GoCompletionSource; 2] = state
            .language_data_at("autocomplete", pos, Assoc::Before)
            .try_into()
            .unwrap();
        let actual = [false, true].map(|explicit| {
            let fixed = fixed(state, pos, explicit).map(|result| result.from);
            let local = local(state, pos, explicit).map(|result| {
                let options = result
                    .options
                    .iter()
                    .map(|item| (&item.label, &item.kind))
                    .collect::<Vec<_>>();
                json!([result.from, options])
            });
            json!([fixed, local])
        });
        assert_eq!(json!(actual), row["completion"], "{name}: {parse}");
    } else {
        let actual = [
            IndentOptions::default(),
            IndentOptions {
                simulate_break: Some(pos),
                ..IndentOptions::default()
            },
            IndentOptions {
                simulate_break: Some(pos),
                simulate_double_break: true,
                ..IndentOptions::default()
            },
        ]
        .map(|options| get_indentation(state, pos, options, None).unwrap());
        assert_eq!(json!(actual), row["indentation"], "{name}: {parse}");
    }
}
