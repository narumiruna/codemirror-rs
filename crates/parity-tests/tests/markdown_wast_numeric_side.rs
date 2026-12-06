use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Assoc, LanguageData,
    language::{
        markdown::{
            MarkdownUnitCodeConfig, MarkdownUnitCodeParser::Wast, markdown_data_facet_utf16,
            markdown_syntax_utf16, markdown_utf16_with_code_languages,
        },
        wast::{
            LANGUAGE_DATA, UNIT_SUBLANGUAGES, WastDataFacet, WastSublanguageMode,
            WastUnitSublanguage,
        },
    },
    language_data::wast_language,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionPlan,
    },
};
use serde_json::{Value, json};

#[test]
fn markdown_wast_numeric_sides_match_pinned_routing() {
    let mut rows = include_str!("fixtures/markdown_wast_numeric_side.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in [
        "@codemirror/lang-markdown",
        "@codemirror/lang-wast",
        "@codemirror/language",
        "@codemirror/state",
        "@lezer/common",
        "@lezer/lr",
        "@lezer/markdown",
    ] {
        assert!(
            packages.iter().any(|package| package["name"] == name),
            "{name}"
        );
    }
    for package in packages {
        let pin = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|table| manifest[table].as_array().unwrap())
            .find(|pin| pin["name"] == package["name"])
            .unwrap();
        for key in ["version", "integrity", "commit"] {
            assert_eq!(package[key], pin[key], "{}: {key}", package["name"]);
        }
    }

    let scope = |value: &'static str| LanguageData::default().with("scope", value);
    let trace = Arc::new(Mutex::new(Vec::new()));
    let root = WastDataFacet::new(Some(scope("wast")));
    let sub = WastUnitSublanguage::new(
        WastSublanguageMode::Extend,
        WastDataFacet::new(Some(scope("sub"))),
        {
            let trace = trace.clone();
            move |node, state| {
                let range = node.range();
                let token = matches!(node.name(), "String" | "Keyword");
                let units = if token {
                    state.text().slice_units(range.clone(), &[10]).unwrap()
                } else {
                    Vec::new()
                };
                trace
                    .lock()
                    .unwrap()
                    .push(json!([node.name(), range.start, range.end, units]));
                token
            }
        },
    );
    let parser = Wast(
        wast_language()
            .configure(Some(true), None)
            .with_node_props(&[
                LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(root.clone()))),
                UNIT_SUBLANGUAGES
                    .add(move |row| (row.name() == "Module").then(|| vec![sub.clone()])),
            ]),
    );
    let extension = Extension::group([
        StateConfig::default().with_line_separator(&[58, 58]).into(),
        markdown_utf16_with_code_languages(
            Default::default(),
            MarkdownUnitCodeConfig {
                code_languages: Arc::new([("wat".encode_utf16().collect(), parser.clone())]),
                default_code_language: Some(parser),
            },
        ),
        markdown_data_facet_utf16().of_utf16(scope("markdown")),
    ]);
    let create = |row: &Value| {
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            extension.clone(),
        )
        .unwrap()
    };
    let first = rows.next().unwrap();
    let initial = create(&first);
    let initial_tree = markdown_syntax_utf16(&initial).unwrap().unwrap();
    let mut state = initial.clone();
    for row in std::iter::once(first).chain(rows) {
        let step = row["step"].as_str().unwrap();
        if row["retained"] == true {
            state = initial.clone();
        } else if let Some(insert) = row["insert"].as_array() {
            let insert = insert
                .iter()
                .map(|unit| u16::try_from(unit.as_u64().unwrap()).unwrap())
                .collect::<Vec<_>>();
            let changes = ChangeSet::of(
                state.text().len(),
                [Change::new(0..0, Text::from_units(&insert).unwrap())],
            )
            .unwrap();
            state = TransactionPlan::new(changes).apply(&state).unwrap().state;
        } else if step != "indented" {
            state = create(&row);
        }
        assert!(trace.lock().unwrap().is_empty(), "{step}: rules are lazy");
        let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
        if row["retained"] == true {
            assert!(Arc::ptr_eq(&initial_tree, &syntax));
        }
        let [overlay] = syntax.code_overlays() else {
            panic!("{step}: expected one overlay")
        };
        let ranges: Vec<_> = overlay
            .included_ranges()
            .iter()
            .map(|range| [range.start, range.end])
            .collect();
        assert_eq!(json!(ranges), row["ranges"], "{step}: code ranges");

        let sides: Vec<f64> = serde_json::from_value(row["sides"].clone()).unwrap();
        let cases: Vec<(usize, Vec<usize>)> = serde_json::from_value(row["cases"].clone()).unwrap();
        for (at, expected) in cases {
            assert_eq!(sides.len(), expected.len());
            for (&side, id) in sides.iter().zip(expected) {
                let check = |data: Vec<&str>, side: f64| {
                    let trace = std::mem::take(&mut *trace.lock().unwrap());
                    assert_eq!(
                        json!([data, trace]),
                        row["outcomes"][id],
                        "{step} at {at}, side {side:?}"
                    );
                };
                check(
                    state.language_data_at_with_side("scope", at, side).unwrap(),
                    side,
                );
                match side {
                    -1.0 => check(
                        state.language_data_at("scope", at, Assoc::Before).unwrap(),
                        side,
                    ),
                    0.0 => check(
                        state.language_data_at_with_side("scope", at, -0.0).unwrap(),
                        -0.0,
                    ),
                    1.0 => check(
                        state.language_data_at("scope", at, Assoc::After).unwrap(),
                        side,
                    ),
                    _ => (),
                }
            }
        }
    }
}
