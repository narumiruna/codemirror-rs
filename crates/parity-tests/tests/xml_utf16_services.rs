use std::{num::NonZeroUsize, sync::Arc};

use codemirror_rs::{
    ConfigurationError, EditError,
    language::{
        lezer::{
            FOLD, INDENT, LrFoldCallback, LrIndentStrategy, LrUnitFold, LrUnitIndent, ParseError,
            SyntaxNode, UNIT_FOLD, UNIT_INDENT,
        },
        xml::xml_syntax_utf16,
    },
    language_data::{json_language, xml_language},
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
    include_str!("fixtures/xml_utf16_services.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn text(row: &Value) -> Text {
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

fn fold_queries(state: &EditorState, row: &Value, mode: &str) {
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

fn indent_queries(state: &EditorState, row: &Value, mode: &str) {
    let expected: Vec<Option<usize>> =
        serde_json::from_value(row[mode]["columns"].clone()).unwrap();
    assert_eq!(expected.len(), state.text().len() + 1);
    let context = IndentContext::new(state, IndentOptions::default()).unwrap();
    for (pos, value) in expected.into_iter().enumerate() {
        assert_eq!(
            get_indentation(&context, pos).unwrap(),
            value,
            "{} {mode}: indentation at {pos}",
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

fn reconfigure(state: &EditorState, slot: &Compartment, extension: Extension) -> EditorState {
    let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
    plan.effects.push(slot.reconfigure(extension));
    plan.apply(state).unwrap().state
}

fn is_n(node: SyntaxNode<'_>, state: &EditorState) -> bool {
    node.children()
        .next()
        .and_then(|first| first.children().find(|child| child.name() == "TagName"))
        .is_some_and(|name| {
            state
                .text()
                .iter_units(name.range())
                .unwrap()
                .eq([u16::from(b'n')])
        })
}

#[test]
fn stock_xml_element_folds_match_the_offline_pin() {
    for row in fixture().filter(|row| !row["stock"].is_null()) {
        let doc = text(&row);
        let state = state(&doc, xml_language().utf16_extension());
        let syntax = xml_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(syntax.tree().root().range(), 0..doc.len());
        assert_eq!(syntax.text(), &doc);
        fold_queries(&state, &row, "stock");
    }
}

#[test]
fn stock_xml_indentation_matches_the_offline_pin() {
    for row in fixture().filter(|row| !row["stock"].is_null()) {
        let state = state(&text(&row), xml_language().utf16_extension());
        indent_queries(&state, &row, "stock");
    }
}

#[test]
fn configured_rules_override_or_remove_stock_without_changing_retained_states() {
    let xml = xml_language();
    let poison_fold: LrUnitFold = Arc::new(|_, _| panic!("overridden fold rule ran"));
    let poison_indent: LrUnitIndent = Arc::new(|_| panic!("overridden indent rule ran"));
    let base = xml.with_node_props(&[
        UNIT_FOLD.add(move |row| (row.name() == "Element").then(|| Some(poison_fold.clone()))),
        UNIT_INDENT.add(move |row| (row.name() == "Element").then(|| Some(poison_indent.clone()))),
    ]);
    let fold: LrUnitFold = Arc::new(|node, state| {
        if !is_n(node, state) {
            return None;
        }
        let units = state.text().to_units();
        let first = units.windows(2).position(|pair| pair == [0xd83d, 0xde00])?;
        let last = units.windows(2).position(|pair| pair == [0xd83e, 0xdd80])?;
        (first < last).then_some(first + 1..last + 1)
    });
    let element: LrUnitIndent = Arc::new(|cx| {
        if is_n(cx.node(), cx.context().state()) {
            Some(cx.base_indent()? + 9)
        } else {
            cx.continue_indentation()
        }
    });
    let attr: LrUnitIndent = Arc::new(|cx| Some(cx.continue_indentation()? + 7));
    let configured = base.with_node_props(&[
        UNIT_FOLD.add(move |row| (row.name() == "Element").then(|| Some(fold.clone()))),
        UNIT_INDENT.add(move |row| match row.name() {
            "Element" => Some(Some(element.clone())),
            "Attribute" => Some(Some(attr.clone())),
            _ => None,
        }),
    ]);
    let removed = base.with_node_props(&[
        UNIT_FOLD.add(|row| (row.name() == "Element").then_some(None)),
        UNIT_INDENT.add(|row| {
            matches!(
                row.name(),
                "Element" | "OpenTag" | "CloseTag" | "SelfClosingTag"
            )
            .then_some(None)
        }),
    ]);
    for row in fixture().filter(|row| !row["configured"].is_null()) {
        let slot = Compartment::new();
        let stock = state(&text(&row), slot.of(xml.utf16_extension()));
        let snapshot = xml_syntax_utf16(&stock).unwrap().unwrap();
        let mut plan = TransactionPlan::new(ChangeSet::of(stock.text().len(), []).unwrap());
        plan.selection = Some(EditorSelection::single(1, 1));
        let selected = plan.apply(&stock).unwrap().state;
        assert!(Arc::ptr_eq(
            &snapshot,
            &xml_syntax_utf16(&selected).unwrap().unwrap()
        ));
        let replaced = reconfigure(&selected, &slot, configured.utf16_extension());
        assert!(!Arc::ptr_eq(
            &snapshot,
            &xml_syntax_utf16(&replaced).unwrap().unwrap()
        ));
        let unset = reconfigure(&replaced, &slot, removed.utf16_extension());
        for (state, mode) in [
            (&unset, "removed"),
            (&stock, "stock"),
            (&replaced, "configured"),
        ] {
            fold_queries(state, &row, mode);
            indent_queries(state, &row, mode);
        }
    }
}

fn indent(state: &EditorState, position: usize) -> Option<usize> {
    get_indentation(
        &IndentContext::new(state, IndentOptions::default()).unwrap(),
        position,
    )
    .unwrap()
}

#[test]
fn strict_xml_rejects_invalid_edits_and_inactive_xml_does_not_supply_services() {
    let row = fixture().find(|row| row["offset"].is_number()).unwrap();
    let doc = text(&row);
    let xml = xml_language();
    let strict = xml.configure(Some(true), Some("strict XML"));
    let slot = Compartment::new();
    let before = state(&doc, slot.of(strict.utf16_extension()));
    let from = row["from"].as_u64().unwrap() as usize;
    let delete_close = TransactionPlan::new(
        ChangeSet::of(doc.len(), [Change::new(from..doc.len(), Text::default())]).unwrap(),
    );
    assert!(matches!(delete_close.clone().apply(&before),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset, .. }
        ))) if offset == row["offset"].as_u64().unwrap() as usize));
    let line = before.text().line(1).unwrap().range;
    assert_eq!(foldable(&before, line.clone()), Some(3..from));
    assert_eq!(indent(&before, from), Some(0));
    let permissive = reconfigure(&before, &slot, xml.utf16_extension());
    let edited = delete_close.apply(&permissive).unwrap().state;
    assert_eq!(foldable(&edited, line.clone()), Some(3..from));
    assert_eq!(indent(&edited, from), Some(3));
    let removed = reconfigure(&edited, &slot, Extension::default());
    assert!(xml_syntax_utf16(&removed).unwrap().is_none());
    assert_eq!(foldable(&removed, line), None);
    assert_eq!(indent(&removed, from), None);

    let json = json_language();
    let lines =
        ["{", " \"data\": \"<x>\"", "}"].map(|line| line.encode_utf16().collect::<Vec<_>>());
    let doc = Text::from_lines(&lines.each_ref().map(Vec::as_slice)).unwrap();
    assert!(strict.parse_utf16(&doc.to_units()).is_err());
    let mixed = state(
        &doc,
        Extension::group([json.utf16_extension(), strict.utf16_extension()]),
    );
    let json_only = state(&doc, json.utf16_extension());
    assert!(xml_syntax_utf16(&mixed).unwrap().is_none());
    let fold = |state: &EditorState| foldable(state, state.text().line(1).unwrap().range);
    assert_eq!(fold(&mixed), fold(&json_only));
    assert!(fold(&mixed).is_some());
    assert_eq!(indent(&mixed, 2), indent(&json_only, 2));
    assert_eq!(indent(&mixed, 2), Some(3));
}

#[test]
fn byte_properties_do_not_replace_the_xml_unit_rules() {
    let row = fixture().next().unwrap();
    let fold: LrFoldCallback = Arc::new(|_, _| panic!("byte fold rule ran in a lossless state"));
    let indent: LrIndentStrategy = Arc::new(|_| panic!("byte indent rule ran in a lossless state"));
    let xml = xml_language().with_node_props(&[
        FOLD.add(move |row| (row.name() == "Element").then(|| Some(fold.clone()))),
        INDENT.add(move |row| (row.name() == "Element").then(|| Some(indent.clone()))),
    ]);
    let state = state(&text(&row), xml.utf16_extension());
    fold_queries(&state, &row, "stock");
    indent_queries(&state, &row, "stock");
}
