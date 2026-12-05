use std::{num::NonZeroUsize, sync::Arc};

use codemirror_rs::{
    language::lezer::{LrUnitIndent, UNIT_INDENT},
    language_data::{go_language, wast_language},
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, StateConfig, TAB_SIZE, Text,
        TextInput, TransactionSpec,
        commands::insert_newline_and_indent,
        language::{INDENT_UNIT, IndentContext, IndentOptions, IndentStyle, get_indentation},
    },
};
use serde_json::Value;

fn document(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(doc: &Text, cursor: usize, language: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(cursor, cursor),
        Extension::group([
            language,
            INDENT_UNIT.of(IndentStyle::parse("   ").unwrap()),
            TAB_SIZE.of(NonZeroUsize::new(8).unwrap()),
            StateConfig::default().with_line_separator(&[58, 58]).into(),
        ]),
    )
    .unwrap()
}

fn indent(state: &EditorState, pos: usize, options: IndentOptions<'_>) -> Option<usize> {
    get_indentation(&IndentContext::new(state, options).unwrap(), pos).unwrap()
}

#[test]
fn exact_columns_and_enter_match_pinned_wast() {
    let module: LrUnitIndent = Arc::new(|_| Some(17));
    let app: LrUnitIndent = Arc::new(|cx| Some(cx.base_indent()? + cx.continue_indentation()? + 5));
    let configured = wast_language().with_node_props(&[UNIT_INDENT.add(move |row| {
        Some(Some(match row.name() {
            "Module" => module.clone(),
            "App" => app.clone(),
            _ => return None,
        }))
    })]);
    let removed = wast_language()
        .with_node_props(&[UNIT_INDENT.add(|row| (row.name() == "App").then_some(None))]);
    for (index, line) in include_str!("fixtures/wast_utf16_indent.jsonl")
        .lines()
        .enumerate()
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let language = match row["variant"].as_str().unwrap() {
            "stock" => wast_language(),
            "configured" => &configured,
            "removed" => &removed,
            _ => panic!("unknown language variant"),
        };
        let doc = document(&row["lines"]);
        let newline = &row["newline"];
        let state = state(
            &doc,
            newline["at"].as_u64().unwrap_or(0) as usize,
            language.utf16_extension(),
        );
        let columns: Vec<Option<usize>> = serde_json::from_value(row["columns"].clone()).unwrap();
        assert_eq!(columns.len(), doc.len() + 1);
        for (pos, expected) in columns.into_iter().enumerate() {
            assert_eq!(
                indent(&state, pos, IndentOptions::default()),
                expected,
                "row {index} at {pos}"
            );
        }
        let queries: Vec<(usize, bool, Option<usize>)> =
            serde_json::from_value(row["queries"].clone()).unwrap();
        for (pos, double, expected) in queries {
            let options = IndentOptions {
                simulate_break: Some(pos),
                simulate_double_break: double,
                ..IndentOptions::default()
            };
            assert_eq!(
                indent(&state, pos, options),
                expected,
                "row {index} simulated at {pos}, double={double}"
            );
        }
        let overridden: Vec<Option<usize>> =
            serde_json::from_value(row["overridden"].clone()).unwrap();
        for (line, expected) in overridden.into_iter().enumerate() {
            let options = IndentOptions {
                override_indentation: Some(&|from| (from == 0).then_some(11)),
                ..IndentOptions::default()
            };
            let pos = doc.line(line + 1).unwrap().range.start;
            assert_eq!(
                indent(&state, pos, options),
                expected,
                "row {index} overridden at {pos}"
            );
        }
        if !newline.is_null() {
            let result = insert_newline_and_indent(&state)
                .unwrap()
                .unwrap()
                .apply(&state)
                .unwrap();
            assert_eq!(
                result.state.text(),
                &document(&newline["lines"]),
                "row {index} after Enter"
            );
            assert_eq!(
                result.state.selection().main().head(),
                newline["head"].as_u64().unwrap() as usize,
                "row {index} after Enter"
            );
        }
    }
}

#[test]
fn configured_indentation_tracks_only_the_active_tree() {
    let rule: LrUnitIndent = Arc::new(|_| Some(41));
    let wast = wast_language()
        .with_node_props(&[UNIT_INDENT.add(move |row| row.is_top().then(|| Some(rule.clone())))]);
    let slot = Compartment::new();
    let before = state(&Text::default(), 0, slot.of(wast.utf16_extension()));
    let apply = |state: &EditorState, extension| {
        state
            .resolve_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(extension)],
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply(state)
            .unwrap()
            .state
    };
    let inactive = apply(
        &before,
        Extension::group([go_language().utf16_extension(), wast.utf16_extension()]),
    );
    let restored = apply(&inactive, wast.utf16_extension());
    for (state, expected) in [(&before, 41), (&inactive, 0), (&restored, 41)] {
        assert_eq!(indent(state, 0, IndentOptions::default()), Some(expected));
    }
}
