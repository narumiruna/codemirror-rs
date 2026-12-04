use std::{num::NonZeroUsize, sync::Arc};

use codemirror_rs::{
    language::lezer::{INDENT, LrIndentStrategy, LrUnitIndent, UNIT_INDENT},
    language_data::{go_language, lezer_language},
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, StateConfig, TAB_SIZE,
        Text, TextInput, TransactionChanges, TransactionSpec,
        commands::insert_newline_and_indent,
        language::{INDENT_UNIT, IndentContext, IndentOptions, IndentStyle, get_indentation},
    },
};
use serde_json::Value;

fn text(lines: &Value) -> Text {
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

#[test]
fn columns_and_enter_match_the_offline_go_pin() {
    let stock = go_language();
    let block: LrUnitIndent = Arc::new(|cx| Some(cx.base_indent()? + 9));
    let configured = stock.with_node_props(&[UNIT_INDENT.add(move |row| match row.name() {
        "Block" => Some(Some(block.clone())),
        "BlockComment" => Some(None),
        _ => None,
    })]);
    for line in include_str!("fixtures/go_utf16_indent.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let doc = text(&row["lines"]);
        let name = row["name"].as_str().unwrap();
        let newline = &row["newline"];
        let state = state(
            &doc,
            serde_json::from_value(newline["at"].clone()).unwrap(),
            if row["configure"] == true {
                &configured
            } else {
                stock
            }
            .utf16_extension(),
        );
        let expected: Vec<Option<usize>> = serde_json::from_value(row["columns"].clone()).unwrap();
        assert_eq!(expected.len(), doc.len() + 1, "{name}");
        let context = IndentContext::new(&state, IndentOptions::default()).unwrap();
        for (pos, expected) in expected.into_iter().enumerate() {
            assert_eq!(
                get_indentation(&context, pos).unwrap(),
                expected,
                "{name} at {pos}"
            );
        }
        let queries: Vec<(usize, bool, Option<usize>)> =
            serde_json::from_value(row["queries"].clone()).unwrap();
        for (pos, double, expected) in queries {
            let context = IndentContext::new(
                &state,
                IndentOptions {
                    simulate_break: Some(pos),
                    simulate_double_break: double,
                    ..IndentOptions::default()
                },
            )
            .unwrap();
            assert_eq!(
                get_indentation(&context, pos).unwrap(),
                expected,
                "{name} at {pos}, double={double}"
            );
        }
        let context = IndentContext::new(
            &state,
            IndentOptions {
                override_indentation: Some(&|_| Some(11)),
                ..IndentOptions::default()
            },
        )
        .unwrap();
        let overrides: Vec<Option<usize>> =
            serde_json::from_value(row["overridden"].clone()).unwrap();
        for (i, expected) in overrides.into_iter().enumerate() {
            let at = doc.line(i + 1).unwrap().range.start;
            assert_eq!(
                get_indentation(&context, at).unwrap(),
                expected,
                "{name} at {at}, overridden"
            );
        }
        let result = insert_newline_and_indent(&state)
            .unwrap()
            .unwrap()
            .apply(&state)
            .unwrap();
        assert_eq!(
            result.state.text(),
            &text(&newline["lines"]),
            "{name}: Enter text"
        );
        assert_eq!(
            result.state.selection().main().head(),
            newline["head"].as_u64().unwrap() as usize,
            "{name}: Enter cursor"
        );
    }
}

#[test]
fn indentation_follows_edits_and_active_language_changes() {
    let slot = Compartment::new();
    let byte: LrIndentStrategy = Arc::new(|_| Some(97));
    let go = go_language().with_node_props(&[
        INDENT.add(move |row| (row.name() == "Block").then(|| Some(byte.clone())))
    ]);
    let lines = ["package p", "  func f() {", "    g(", "    )", "  }"];
    let lines = lines.map(|line| line.encode_utf16().collect::<Vec<_>>());
    let doc = Text::from_lines(&lines.each_ref().map(Vec::as_slice)).unwrap();
    let before = state(&doc, 0, slot.of(go.utf16_extension()));
    let indent = |state: &EditorState, line: usize| {
        let at = state.text().line(line).unwrap().range.start;
        let cx = IndentContext::new(state, IndentOptions::default()).unwrap();
        get_indentation(&cx, at).unwrap()
    };
    assert_eq!(indent(&before, 3), Some(5)); // The byte override does not apply.
    assert_eq!(indent(&before, 4), Some(4));
    let at = doc.line(3).unwrap().range.end;
    let edited = before
        .resolve_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range: at..at,
                insert: TextInput::Units(&[32, 32, 48, 44]),
            }])),
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(&before)
        .unwrap()
        .state;
    assert_eq!(indent(&edited, 4), Some(5)); // Align the closer to the opener now.
    let top: LrUnitIndent = Arc::new(|_| Some(19));
    let lezer = lezer_language()
        .with_node_props(&[UNIT_INDENT.add(move |row| row.is_top().then(|| Some(top.clone())))]);
    let inactive = edited
        .resolve_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(Extension::group([
                lezer.utf16_extension(),
                go.utf16_extension(),
            ]))],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(&edited)
        .unwrap()
        .state;
    assert_eq!(indent(&inactive, 2), Some(19));
    assert_eq!(indent(&before, 4), Some(4));
}
