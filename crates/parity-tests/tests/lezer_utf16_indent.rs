use std::{num::NonZeroUsize, sync::Arc};

use codemirror_rs::{
    Assoc,
    language::lezer::{LrUnitIndent, UNIT_INDENT},
    language_data::{go_language, lezer_language},
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, StateConfig, TAB_SIZE, Text,
        TextInput, TransactionSpec,
        commands::insert_newline_and_indent,
        language::{INDENT_UNIT, IndentContext, IndentOptions, IndentStyle, get_indentation},
    },
};
use serde_json::Value;

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lezer_utf16_indent.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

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

fn check_columns(state: &EditorState, row: &Value) {
    let doc = state.text();
    let name = row["name"].as_str().unwrap();
    let expected: Vec<Option<usize>> = serde_json::from_value(row["columns"].clone()).unwrap();
    assert_eq!(expected.len(), doc.len() + 1, "{name}");
    let context = IndentContext::new(state, IndentOptions::default()).unwrap();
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
            state,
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
    let overrides: Vec<Option<usize>> = serde_json::from_value(row["overridden"].clone()).unwrap();
    let context = IndentContext::new(
        state,
        IndentOptions {
            override_indentation: Some(&|start| (start == 0).then_some(11)),
            ..IndentOptions::default()
        },
    )
    .unwrap();
    for (index, expected) in overrides.into_iter().enumerate() {
        let pos = doc.line(index + 1).unwrap().range.start;
        assert_eq!(
            get_indentation(&context, pos).unwrap(),
            expected,
            "{name} at {pos}, overridden"
        );
    }
}

#[test]
fn stock_columns_match_pinned_lezer_at_exact_unit_positions() {
    for row in rows().filter(|row| row["configured"] == false) {
        let state = state(
            &document(&row["lines"]),
            0,
            lezer_language().utf16_extension(),
        );
        check_columns(&state, &row);
    }
}

#[test]
fn configured_columns_match_pinned_lezer_callbacks() {
    let grammar: LrUnitIndent = Arc::new(|_| Some(19));
    let body: LrUnitIndent =
        Arc::new(|cx| Some(cx.continue_indentation()? + cx.base_indent()? + 9));
    let paren: LrUnitIndent = Arc::new(|_| None);
    let inline: LrUnitIndent = Arc::new(|cx| {
        let pos = cx.position();
        let after = cx.context().text_after_pos(pos, Assoc::After)?;
        Some(cx.node().range().start + pos + after.len())
    });
    let language = lezer_language().with_node_props(&[UNIT_INDENT.add(move |row| {
        Some(Some(match row.name() {
            "Grammar" => grammar.clone(),
            "Body" => body.clone(),
            "ParenExpression" => paren.clone(),
            "InlineRule" => inline.clone(),
            _ => return None,
        }))
    })]);
    for row in rows().filter(|row| row["configured"] == true) {
        let state = state(&document(&row["lines"]), 0, language.utf16_extension());
        check_columns(&state, &row);
    }
}

#[test]
fn indentation_uses_only_the_active_configured_attachment() {
    let rule: LrUnitIndent = Arc::new(|_| Some(19));
    let configured = lezer_language()
        .with_node_props(&[UNIT_INDENT.add(move |row| row.is_top().then(|| Some(rule.clone())))]);
    let removed =
        configured.with_node_props(&[UNIT_INDENT.add(|row| row.is_top().then_some(None))]);
    let slot = Compartment::new();
    let go = go_language().utf16_extension();
    let before = state(&Text::default(), 0, slot.of(configured.utf16_extension()));
    let reconfigure = |language| {
        before
            .resolve_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(language)],
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply(&before)
            .unwrap()
            .state
    };
    let inactive = reconfigure(Extension::group([go, configured.utf16_extension()]));
    let cleared = reconfigure(removed.utf16_extension());
    let at_start = |state: &EditorState| {
        get_indentation(
            &IndentContext::new(state, IndentOptions::default()).unwrap(),
            0,
        )
        .unwrap()
    };
    assert_eq!(at_start(&inactive), Some(0));
    assert_eq!(at_start(&cleared), Some(0));
    assert_eq!(at_start(&before), Some(19));
}

#[test]
fn newline_splits_the_same_line_syntax_gap() {
    for row in rows().filter(|row| !row["newline"].is_null()) {
        let newline = &row["newline"];
        let state = state(
            &document(&row["lines"]),
            serde_json::from_value(newline["at"].clone()).unwrap(),
            lezer_language().utf16_extension(),
        );
        let result = insert_newline_and_indent(&state)
            .unwrap()
            .unwrap()
            .apply(&state)
            .unwrap();
        assert_eq!(result.state.text(), &document(&newline["lines"]));
        assert_eq!(
            result.state.selection().main().head(),
            newline["head"].as_u64().unwrap() as usize
        );
    }
}
