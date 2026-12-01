use std::num::NonZeroUsize;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, TAB_SIZE, Transaction,
    language::{INDENT_UNIT, IndentOptions, IndentStyle, get_indentation},
    language_data::{PhpBase, PhpSupportConfig, php_configured},
};
use serde_json::Value;

fn check(state: &EditorState, rows: &Value, label: &str) {
    let rows: Vec<(usize, u8, Option<usize>)> = serde_json::from_value(rows.clone()).unwrap();
    let lines = state.text();
    for (at, mode, expected) in rows {
        let line = lines.line_at(at).unwrap();
        let previous = lines.line(line.number - 1).unwrap().range.start;
        let override_indent = |start| (start == previous).then_some(6usize);
        let options = IndentOptions {
            override_indentation: (mode == 3)
                .then_some(&override_indent as &dyn Fn(usize) -> Option<usize>),
            simulate_break: matches!(mode, 1 | 2).then_some(at),
            simulate_double_break: mode == 2,
        };
        assert_eq!(
            get_indentation(state, at, options, None).unwrap(),
            expected,
            "{label}: indentation at original byte {at}, mode {mode}"
        );
    }
}

#[test]
fn php_html_host_indentation_uses_original_line_columns() {
    for row in include_str!("fixtures/php_html_indent_columns.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let config = PhpSupportConfig {
            base: if row["hasHtml"].as_bool().unwrap() {
                PhpBase::Default
            } else {
                PhpBase::None
            },
            ..Default::default()
        };
        let ext = Extension::group([
            php_configured(config),
            TAB_SIZE.of(NonZeroUsize::new(4).unwrap()),
            INDENT_UNIT.of(IndentStyle::parse("   ").unwrap()),
        ]);
        let mut state = EditorState::with_extensions(source, ext.clone()).unwrap();
        check(&state, &row["before"], name);
        if let Some(edit) = row.get("edit") {
            let retained = state.clone();
            let at = usize::try_from(edit["at"].as_u64().unwrap()).unwrap();
            let insert = edit["insert"].as_str().unwrap();
            let change = |range, text| {
                Transaction::new(ChangeSet::single(Change::new(range, text)).unwrap())
            };
            state.update(change(at..at, insert)).unwrap();
            check(&state, &edit["after"], name);
            let fresh = EditorState::with_extensions(state.text().as_str(), ext).unwrap();
            check(&fresh, &edit["after"], name);
            check(&retained, &row["before"], name);
            state.update(change(at..at + insert.len(), "")).unwrap();
            assert_eq!(state.text().as_str(), source);
            check(&state, &row["before"], name);
        }
    }
}
