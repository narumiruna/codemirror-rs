use std::{num::NonZeroUsize, sync::Arc};

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, TAB_SIZE, Transaction,
    language::{
        INDENT_UNIT, IndentOptions, IndentStyle, StreamSettings, get_indentation,
        wast::{CLOSED_BY, INDENT, WastIndentStrategy},
    },
    language_data::{LANGUAGES, LanguageDescription, NativeSyntax, attached_language_snapshot},
};
use serde_json::Value;

#[test]
fn wast_configured_delimiter_roles_drive_indentation() {
    let entry = LanguageDescription::match_filename(LANGUAGES, "module.wat").unwrap();
    let support = entry.native_support_load().load().unwrap();
    let stock = support.wast_language().unwrap();
    let names = |values: &[&str]| {
        let values = values.iter().map(ToString::to_string).collect::<Vec<_>>();
        CLOSED_BY.add(move |node| node.is("Keyword").then(|| values.clone()))
    };
    let role = stock.with_node_props(&[names(&["Keyword"])]);
    let empty = stock.with_node_props(&[names(&[])]);
    let explicit: WastIndentStrategy = Arc::new(|_| Some(21));
    let explicit =
        role.with_node_props(&[INDENT.add(move |n| n.is("Module").then(|| explicit.clone()))]);
    let continued: WastIndentStrategy = Arc::new(|cx| cx.continue_indent().map(|next| next + 1));
    let continued =
        role.with_node_props(&[INDENT.add(move |n| n.is("Keyword").then(|| continued.clone()))]);
    let slot = Compartment::new();
    let settings = StreamSettings {
        tab_size: NonZeroUsize::new(8).unwrap(),
        indent_unit: 3,
    };
    let records: Vec<Value> = include_str!("fixtures/wast_delimiter_indent.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    let source = |index: usize| records[index]["source"].as_str().unwrap();
    let make = |source, language: &codemirror_rs::language_data::WastLanguage| {
        EditorState::with_extensions(
            source,
            Extension::group([
                slot.of(language.extension()),
                TAB_SIZE.of(settings.tab_size),
                INDENT_UNIT.of(IndentStyle::parse("   ").unwrap()),
            ]),
        )
        .unwrap()
    };
    let original = make(source(0), &role);
    let from = source(0).rfind("end").unwrap();
    let mut edited = original.clone();
    edited
        .update(Transaction::new(
            ChangeSet::single(Change::new(from..from + 3, "1")).unwrap(),
        ))
        .unwrap();
    let mut reset = edited.clone();
    reset
        .update(Transaction::default().with_effects([slot.reconfigure(stock.extension())]))
        .unwrap();
    let number = |value: &Value| value.as_u64().map(|value| usize::try_from(value).unwrap());
    for (index, row) in records.iter().enumerate() {
        let name = row["name"].as_str().unwrap();
        let state = match index {
            0 | 2 => original.clone(),
            1 => edited.clone(),
            3 => reset.clone(),
            _ => make(
                source(index),
                match row["config"].as_str().unwrap() {
                    "role" => &role,
                    "empty" => &empty,
                    "explicit" => &explicit,
                    "continue" => &continued,
                    config => panic!("unexpected configuration: {config}"),
                },
            ),
        };
        assert_eq!(state.text().as_str(), source(index), "{name}");
        let snapshot = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Wast(doc) = snapshot.syntax() else {
            panic!("expected attached WAST syntax");
        };
        for query in row["queries"].as_array().unwrap() {
            let at = number(&query["position"]).unwrap();
            let expected = number(&query["column"]);
            let line_override = |start| (start == 0).then(|| number(&query["override"])).flatten();
            let options = IndentOptions {
                override_indentation: Some(&line_override),
                simulate_break: number(&query["simulateBreak"]),
                simulate_double_break: query["double"].as_bool().unwrap(),
            };
            assert_eq!(
                get_indentation(&state, at, options, None).unwrap(),
                expected,
                "{name}: attached at {at}, {query}"
            );
            assert_eq!(
                doc.indentation(at, settings, options),
                expected,
                "{name}: standalone at {at}, {query}"
            );
        }
    }
}
