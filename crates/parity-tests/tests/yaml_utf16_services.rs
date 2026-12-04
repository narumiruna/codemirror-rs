use std::{num::NonZeroUsize, sync::Arc};

use codemirror_rs::{
    language::{
        lezer::{
            FOLD, INDENT, LrFoldCallback, LrIndentStrategy, LrUnitFold, LrUnitIndent, UNIT_FOLD,
            UNIT_INDENT,
        },
        yaml::yaml_syntax_utf16,
    },
    language_data::{json_language, yaml_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig,
        TAB_SIZE, Text, TextInput, TransactionPlan,
        language::{
            INDENT_UNIT, IndentContext, IndentOptions, IndentStyle, foldable, get_indentation,
        },
    },
};
use serde_json::{Value, json};

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/yaml_utf16_services.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn document(row: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(doc: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        Extension::group([
            extension,
            INDENT_UNIT.of(IndentStyle::parse("   ").unwrap()),
            TAB_SIZE.of(NonZeroUsize::new(8).unwrap()),
            StateConfig::default().with_line_separator(&[58, 58]).into(),
        ]),
    )
    .unwrap()
}

fn check_folds(state: &EditorState, row: &Value, mode: &str) {
    let queries: Vec<[usize; 2]> = serde_json::from_value(row["folds"].clone()).unwrap();
    for (i, [from, to]) in queries.into_iter().enumerate() {
        assert_eq!(
            json!(foldable(state, from..to).map(|r| [r.start, r.end])),
            row[mode]["folds"][i],
            "{} {mode}: fold at {from}..{to}",
            row["name"]
        );
    }
}

fn check_indent(state: &EditorState, row: &Value, mode: &str) {
    let columns: Vec<Option<usize>> = serde_json::from_value(row[mode]["columns"].clone()).unwrap();
    assert_eq!(columns.len(), state.text().len() + 1);
    let context = IndentContext::new(state, IndentOptions::default()).unwrap();
    for (pos, expected) in columns.into_iter().enumerate() {
        assert_eq!(
            get_indentation(&context, pos).unwrap(),
            expected,
            "{} {mode}: default indentation at {pos}",
            row["name"]
        );
    }
    let options: Vec<(usize, Option<usize>, bool, bool)> =
        serde_json::from_value(row["options"].clone()).unwrap();
    for (i, (pos, simulate_break, simulate_double_break, use_override)) in
        options.into_iter().enumerate()
    {
        let lookup = |start| Some(if start == 0 { 11 } else { 5 });
        let context = IndentContext::new(
            state,
            IndentOptions {
                simulate_break,
                simulate_double_break,
                override_indentation: use_override.then_some(&lookup),
            },
        )
        .unwrap();
        assert_eq!(
            json!(get_indentation(&context, pos).unwrap()),
            row[mode]["options"][i],
            "{} {mode}: indentation at {pos}, split {simulate_break:?}, double {simulate_double_break}, override {use_override}",
            row["name"]
        );
    }
}

#[test]
fn stock_yaml_folds_match_the_offline_pin() {
    for row in fixture() {
        let doc = document(&row);
        let state = state(&doc, yaml_language().utf16_extension());
        let syntax = yaml_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(syntax.tree().root().range(), 0..doc.len());
        assert_eq!(syntax.text(), &doc);
        check_folds(&state, &row, "stock");
    }
}

#[test]
fn stock_yaml_indentation_matches_the_offline_pin() {
    for row in fixture() {
        let state = state(&document(&row), yaml_language().utf16_extension());
        check_indent(&state, &row, "stock");
    }
}

#[test]
fn replacing_a_stored_break_with_content_lf_keeps_units_but_changes_services() {
    let before = fixture().find(|row| row["name"] == "stored LF").unwrap();
    let after = fixture()
        .find(|row| row["name"] == "content LF with the same flattened units")
        .unwrap();
    let doc = document(&before);
    let state = state(&doc, yaml_language().utf16_extension());
    let break_at = doc.line(1).unwrap().range.end;
    let lf = Text::from_lines(&[&[10]]).unwrap();
    let plan = TransactionPlan::new(
        ChangeSet::of(doc.len(), [Change::new(break_at..break_at + 1, lf)]).unwrap(),
    );
    let edited = plan.apply(&state).unwrap().state;
    assert_eq!(state.text().to_units(), edited.text().to_units());
    assert_eq!(edited.text(), &document(&after));
    for (snapshot, row) in [(&edited, &after), (&state, &before)] {
        check_folds(snapshot, row, "stock");
        check_indent(snapshot, row, "stock");
    }
}

#[test]
fn configured_rules_and_active_language_changes_preserve_retained_results() {
    let row = fixture().find(|row| !row["configured"].is_null()).unwrap();
    let yaml = yaml_language();
    let fold: LrUnitFold = Arc::new(|_, state| {
        let units = state.text().to_units();
        let from = units.windows(2).position(|pair| pair == [0xd83d, 0xde00])?;
        let to = units.windows(2).position(|pair| pair == [0xd83e, 0xdd80])?;
        Some(from + 1..to + 1)
    });
    let flow: LrUnitIndent = Arc::new(|cx| Some(cx.base_indent()? + 9));
    let quoted: LrUnitIndent = Arc::new(|cx| Some(cx.continue_indentation()? + 7));
    let configured = yaml.with_node_props(&[
        UNIT_FOLD.add(move |row| (row.name() == "FlowSequence").then(|| Some(fold.clone()))),
        UNIT_INDENT.add(move |row| match row.name() {
            "FlowSequence" => Some(Some(flow.clone())),
            "QuotedLiteral" => Some(Some(quoted.clone())),
            _ => None,
        }),
    ]);
    let removed = configured.with_node_props(&[
        UNIT_FOLD.add(|row| (row.name() == "FlowSequence").then_some(None)),
        UNIT_INDENT
            .add(|row| matches!(row.name(), "FlowSequence" | "QuotedLiteral").then_some(None)),
    ]);
    let slot = Compartment::new();
    let stock = state(&document(&row), slot.of(yaml.utf16_extension()));
    let snapshot = yaml_syntax_utf16(&stock).unwrap().unwrap();
    let plan = || TransactionPlan::new(ChangeSet::of(stock.text().len(), []).unwrap());
    let mut selection = plan();
    selection.selection = Some(EditorSelection::single(3, 3));
    let selected = selection.apply(&stock).unwrap().state;
    assert!(Arc::ptr_eq(
        &snapshot,
        &yaml_syntax_utf16(&selected).unwrap().unwrap()
    ));
    let update = |state: &EditorState, extension| {
        let mut plan = plan();
        plan.effects.push(slot.reconfigure(extension));
        plan.apply(state).unwrap().state
    };
    let custom = update(
        &selected,
        Extension::group([configured.utf16_extension(), yaml.utf16_extension()]),
    );
    assert!(!Arc::ptr_eq(
        &snapshot,
        &yaml_syntax_utf16(&custom).unwrap().unwrap()
    ));
    let unset = update(
        &custom,
        Extension::group([removed.utf16_extension(), yaml.utf16_extension()]),
    );
    let other = update(
        &unset,
        Extension::group([
            json_language().utf16_extension(),
            configured.utf16_extension(),
            yaml.utf16_extension(),
        ]),
    );
    let detached = update(&other, Extension::default());
    for state in [&other, &detached] {
        assert!(yaml_syntax_utf16(state).unwrap().is_none());
    }
    for (state, mode) in [
        (&detached, "detached"),
        (&other, "other"),
        (&unset, "removed"),
        (&custom, "configured"),
        (&stock, "stock"),
    ] {
        check_folds(state, &row, mode);
        check_indent(state, &row, mode);
    }
}

#[test]
fn byte_properties_do_not_replace_yaml_unit_rules() {
    let row = fixture().next().unwrap();
    let fold: LrFoldCallback = Arc::new(|_, _| panic!("byte fold in lossless YAML"));
    let indent: LrIndentStrategy = Arc::new(|_| panic!("byte indent in lossless YAML"));
    let yaml = yaml_language().with_node_props(&[
        FOLD.add(move |row| (row.name() == "FlowSequence").then(|| Some(fold.clone()))),
        INDENT.add(move |row| {
            matches!(row.name(), "FlowSequence" | "Stream").then(|| Some(indent.clone()))
        }),
    ]);
    let state = state(&document(&row), yaml.utf16_extension());
    check_folds(&state, &row, "stock");
    check_indent(&state, &row, "stock");
}
