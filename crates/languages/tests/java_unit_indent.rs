use std::{
    num::NonZeroUsize,
    sync::{Arc, Mutex},
};

use codemirror_commands::utf16::insert_newline_and_indent;
use codemirror_languages::{
    language::{
        java::{JavaTop, java_syntax_utf16},
        lezer::{CLOSED_BY, INDENT, LrIndentStrategy, LrUnitIndent, UNIT_INDENT},
        utf16::{INDENT_UNIT, IndentContext, IndentOptions, IndentStyle, get_indentation},
    },
    language_data::{java_language, json_language},
};
use codemirror_state::utf16::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Precedence,
    StateConfig, TAB_SIZE, Text, TextInput, TransactionPlan,
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = (JavaTop, Value)> {
    include_str!("fixtures/java_unit_indent.jsonl")
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            let top = match row["top"].as_str().unwrap() {
                "Program" => JavaTop::Program,
                "ClassContent" => JavaTop::ClassContent,
                name => panic!("unexpected Java top: {name}"),
            };
            (top, row)
        })
}

fn text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(doc: &Text, language: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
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
fn stock_unit_rows_match_the_pin_and_leave_byte_props_independent() {
    for (top, row) in cases().filter(|(_, row)| row["terms"].is_array()) {
        let stock = java_language().configure(Some(top), None, None);
        let removed = stock.with_node_props(&[
            UNIT_INDENT.add(|row| row.prop(&UNIT_INDENT).is_some().then_some(None))
        ]);
        let terms: Vec<_> = stock
            .node_types()
            .filter(|row| row.prop(&UNIT_INDENT).is_some_and(Option::is_some))
            .map(|row| row.term())
            .collect();
        assert_eq!(json!(terms), row["terms"], "{top:?}");
        for (old, new) in stock.node_types().zip(removed.node_types()) {
            match (old.prop(&INDENT), new.prop(&INDENT)) {
                (Some(Some(old)), Some(Some(new))) => assert!(Arc::ptr_eq(old, new)),
                (None, None) => (),
                _ => panic!("changed byte rule on {}", old.name()),
            }
            assert!(new.prop(&UNIT_INDENT).is_none_or(Option::is_none));
        }
    }
}

#[test]
fn exact_columns_simulated_breaks_and_enter_match_the_pin() {
    for (top, row) in cases().filter(|(_, row)| row["columns"].is_array()) {
        let stock = java_language().configure(Some(top), None, None);
        let doc = text(&row["lines"]);
        let state = state(&doc, stock.utf16_extension());
        let name = row["name"].as_str().unwrap();
        let expected: Vec<Option<usize>> = serde_json::from_value(row["columns"].clone()).unwrap();
        assert_eq!(expected.len(), doc.len() + 1, "{top:?}: {name}");
        let context = IndentContext::new(&state, IndentOptions::default()).unwrap();
        for (pos, expected) in expected.into_iter().enumerate() {
            assert_eq!(
                get_indentation(&context, pos).unwrap(),
                expected,
                "{top:?}: {name} at {pos}"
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
                "{top:?}: {name} at {pos}, double={double}"
            );
        }
        let overridden: Vec<(usize, Option<usize>)> =
            serde_json::from_value(row["overridden"].clone()).unwrap();
        let reference = |start| {
            overridden
                .iter()
                .any(|&(pos, _)| pos == start)
                .then_some(17)
        };
        let context = IndentContext::new(
            &state,
            IndentOptions {
                override_indentation: Some(&reference),
                ..IndentOptions::default()
            },
        )
        .unwrap();
        for &(pos, expected) in &overridden {
            assert_eq!(
                get_indentation(&context, pos).unwrap(),
                expected,
                "{top:?}: {name} at {pos}, overridden"
            );
        }
        if let Some(enter) = row["enter"].as_array() {
            let at = serde_json::from_value(enter[0].clone()).unwrap();
            let selected = state
                .update(
                    &ChangeSet::of(doc.len(), []).unwrap(),
                    Some(EditorSelection::single(at, at)),
                )
                .unwrap()
                .state;
            let result = insert_newline_and_indent(&selected)
                .unwrap()
                .unwrap()
                .apply(&selected)
                .unwrap();
            assert_eq!(result.state.text(), &text(&enter[1]), "{top:?}: Enter text");
            assert_eq!(
                json!(result.state.selection().main().head()),
                enter[2],
                "{top:?}: Enter head"
            );
        }
    }
}

#[test]
fn configured_indentation_uses_only_the_winning_retained_snapshot() {
    for (top, row) in cases().filter(|(_, row)| row["name"] == "winning and retained") {
        let byte: LrIndentStrategy = Arc::new(|_| panic!("byte rule ran"));
        let stock = java_language()
            .configure(Some(top), None, None)
            .with_node_props(&[
                INDENT.add(move |row| (row.name() == "Block").then(|| Some(byte.clone())))
            ]);
        let poison: LrUnitIndent = Arc::new(|_| panic!("superseded Java indentation rule ran"));
        let poison =
            stock
                .with_node_props(&[UNIT_INDENT
                    .add(move |row| (row.name() == "Block").then(|| Some(poison.clone())))]);
        let trace = Arc::new(Mutex::new(Vec::new()));
        let block: LrUnitIndent = Arc::new({
            let trace = trace.clone();
            move |cx| {
                let range = cx.node().range();
                trace.lock().unwrap().push([
                    range.start,
                    range.end,
                    cx.position(),
                    cx.context().state().selection().main().head(),
                ]);
                Some(cx.continue_indentation()? + 7)
            }
        });
        let replaced = poison.with_node_props(&[
            UNIT_INDENT.add(move |row| (row.name() == "Block").then(|| Some(block.clone()))),
            CLOSED_BY.add(|row| (row.name() == "(").then(|| vec!["]".to_owned()])),
        ]);
        let removed = poison
            .with_node_props(&[UNIT_INDENT
                .add(|row| matches!(row.name(), "Block" | "BlockComment").then_some(None))]);
        let slot = Compartment::new();
        let doc = text(&row["lines"]);
        let original = state(
            &doc,
            slot.of(Extension::group([
                stock.utf16_extension(),
                poison.utf16_extension(),
            ])),
        );
        let install = |state: &EditorState, extensions: [Extension; 2]| {
            let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
            plan.effects
                .push(slot.reconfigure(Extension::group(extensions)));
            plan.apply(state).unwrap().state
        };
        let configured = install(
            &original,
            [replaced.utf16_extension(), poison.utf16_extension()],
        );
        let at = serde_json::from_value(row["selectedAt"].clone()).unwrap();
        let selected = configured
            .update(
                &ChangeSet::of(doc.len(), []).unwrap(),
                Some(EditorSelection::single(at, at)),
            )
            .unwrap()
            .state;
        let snapshot = java_syntax_utf16(&configured).unwrap().unwrap();
        assert!(Arc::ptr_eq(
            &snapshot,
            &java_syntax_utf16(&selected).unwrap().unwrap()
        ));
        let at: usize = serde_json::from_value(row["editAt"].clone()).unwrap();
        let insert: Vec<u16> = serde_json::from_value(row["insert"].clone()).unwrap();
        let changes = ChangeSet::of(
            doc.len(),
            [Change::new(at..at, Text::from_lines(&[&insert]).unwrap())],
        )
        .unwrap();
        let edited = selected.update(&changes, None).unwrap().state;
        assert!(!Arc::ptr_eq(
            &snapshot,
            &java_syntax_utf16(&edited).unwrap().unwrap()
        ));
        let unset = install(
            &selected,
            [removed.utf16_extension(), poison.utf16_extension()],
        );
        let shadowed = install(
            &selected,
            [stock.utf16_extension(), replaced.utf16_extension()],
        );
        let other = install(
            &selected,
            [
                poison.utf16_extension(),
                json_language()
                    .utf16_extension()
                    .with_precedence(Precedence::High),
            ],
        );
        let probes: Vec<usize> = serde_json::from_value(row["queries"].clone()).unwrap();
        for (step, state, winner) in [
            ("stock", &original, Some(&stock)),
            ("configured", &configured, Some(&replaced)),
            ("selected", &selected, Some(&replaced)),
            ("edited", &edited, Some(&replaced)),
            ("removed", &unset, Some(&removed)),
            ("shadowed", &shadowed, Some(&stock)),
            ("other", &other, None),
            ("retained", &selected, Some(&replaced)),
            ("original", &original, Some(&stock)),
        ] {
            let syntax = java_syntax_utf16(state).unwrap();
            assert!(
                syntax.as_ref().map(|s| s.language()) == winner,
                "{top:?}: {step}"
            );
            let context = IndentContext::new(state, IndentOptions::default()).unwrap();
            let indent = |pos| get_indentation(&context, pos).unwrap();
            let columns = match step {
                "other" => vec![indent(0), indent(*probes.last().unwrap())],
                "edited" => probes
                    .iter()
                    .map(|&pos| indent(pos + if pos >= at { insert.len() } else { 0 }))
                    .collect(),
                _ => probes.iter().copied().map(indent).collect(),
            };
            assert_eq!(json!(columns), row[step][0], "{top:?}: {step} columns");
            assert_eq!(
                json!(std::mem::take(&mut *trace.lock().unwrap())),
                row[step][1],
                "{top:?}: {step} trace"
            );
        }
    }
}
