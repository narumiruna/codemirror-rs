use std::sync::{Arc, LazyLock};

use codemirror_rs::{
    Assoc,
    language::{
        lezer::{
            CLOSED_BY, LrUnitBracketHandle, NodePropSource, OPENED_BY, SyntaxTree,
            UNIT_BRACKET_MATCHING_HANDLE,
        },
        wast::{parse_raw_utf16, wast_syntax_utf16},
    },
    language_data::{go_language, lezer_language, wast_language},
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionChanges, TransactionSpec,
        language::{BracketConfig, BracketMatch, bracket_near, match_brackets},
    },
};
use serde_json::{Value, json};

fn roles(open: &'static str, close: &'static str) -> [NodePropSource; 2] {
    [
        CLOSED_BY.add(move |row| row.is(open).then(|| vec![close.into()])),
        OPENED_BY.add(move |row| row.is(close).then(|| vec![open.into()])),
    ]
}

fn handles(
    open: &'static str,
    close: &'static str,
    select: LrUnitBracketHandle,
) -> [NodePropSource; 3] {
    let [opening, closing] = roles(open, close);
    [
        opening,
        closing,
        UNIT_BRACKET_MATCHING_HANDLE
            .add(move |row| (row.is(open) || row.is(close)).then(|| Some(select.clone()))),
    ]
}

#[test]
fn directional_and_caret_queries_match_pinned_lr_languages() {
    for line in include_str!("fixtures/lr_unit_brackets.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let extension = match (row["lang"].as_str().unwrap(), row["mode"].as_str()) {
            ("go", Some("empty")) => go_language()
                .with_node_props(&[CLOSED_BY.add(|row| row.is("(").then(Vec::new))])
                .utf16_extension(),
            ("wast", Some("app")) => wast_language()
                .with_node_props(&roles("App", "String"))
                .utf16_extension(),
            ("wast", Some("wastHandle")) => wast_language()
                .with_node_props(&handles(
                    "App",
                    "String",
                    Arc::new(|node| node.children().find(|child| child.name() == "Keyword")),
                ))
                .utf16_extension(),
            ("wast", Some("emptyHandle")) => wast_language()
                .with_node_props(&handles(
                    "App",
                    "App",
                    Arc::new(|node| {
                        node.children()
                            .find(|child| child.is_error())
                            .or_else(|| node.children().find(|child| child.name() == "Keyword"))
                    }),
                ))
                .utf16_extension(),
            ("lezer", Some("lezerHandle")) => lezer_language()
                .with_node_props(&handles(
                    "RuleDeclaration",
                    "RuleDeclaration",
                    Arc::new(|node| node.children().find(|child| child.name() == "RuleName")),
                ))
                .utf16_extension(),
            ("go", Some("goHandle")) => go_language()
                .with_node_props(&handles(
                    "VarDecl",
                    "VarDecl",
                    Arc::new(|node| node.children().find(|child| child.name() == "var")),
                ))
                .utf16_extension(),
            ("wast", Some("root")) => wast_language()
                .with_node_props(&[
                    CLOSED_BY.add(|row| row.is_top().then(Vec::new)),
                    OPENED_BY.add(|row| row.is_top().then(Vec::new)),
                ])
                .utf16_extension(),
            ("go", None) => go_language().utf16_extension(),
            ("lezer", None) => lezer_language().utf16_extension(),
            ("wast", None) => wast_language().utf16_extension(),
            _ => panic!("unknown fixture mode: {row}"),
        };
        let separator: Option<Vec<u16>> = serde_json::from_value(row["separator"].clone()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            Extension::group([
                extension,
                StateConfig::new(separator.as_deref().unwrap_or_default(), false).into(),
            ]),
        )
        .unwrap();
        let pairs: Option<Vec<u16>> = serde_json::from_value(row["brackets"].clone()).unwrap();
        let config = BracketConfig {
            brackets: pairs.as_deref().unwrap_or_default(),
            max_scan_distance: row["distance"].as_u64().unwrap_or_default() as usize,
            ..Default::default()
        };
        for at in 0..=text.len() {
            let probes = [
                match_brackets(&state, at, Assoc::After, config),
                match_brackets(&state, at, Assoc::Before, config),
                bracket_near(
                    &state,
                    at,
                    BracketConfig {
                        after_cursor: false,
                        ..config
                    },
                ),
                bracket_near(&state, at, config),
            ];
            for (i, probe) in probes.into_iter().enumerate() {
                let result = probe.unwrap().map(encode);
                assert_eq!(
                    json!(result),
                    row["queries"][at][i],
                    "{}: at {at}, probe {i}",
                    row["name"]
                );
            }
        }
    }
}

#[test]
fn matching_uses_the_current_active_snapshot_and_preserves_retained_states() {
    let slot = Compartment::new();
    let wast = "(module \")\")";
    let go = "package p\nvar _ = f(\")\")";
    let state = EditorState::new_with_extensions(
        TextInput::Units(&wast.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0),
        slot.of(Extension::group([
            wast_language().utf16_extension(),
            go_language().utf16_extension(),
        ])),
    )
    .unwrap();
    let pair = |state: &EditorState, open| {
        let result = match_brackets(state, open, Assoc::After, BracketConfig::default())
            .unwrap()
            .unwrap();
        assert!(result.matched);
        result.end.unwrap().start
    };
    let wast_close = wast.rfind(')').unwrap();
    assert_eq!(pair(&state, 0), wast_close);

    let selected = state
        .update_specs(&[], Some(EditorSelection::single(1, 1)))
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &wast_syntax_utf16(&state).unwrap().unwrap(),
        &wast_syntax_utf16(&selected).unwrap().unwrap(),
    ));
    assert_eq!(pair(&selected, 0), wast_close);

    let switched = selected
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range: 0..selected.text().len(),
                insert: TextInput::Units(&go.encode_utf16().collect::<Vec<_>>()),
            }])),
            effects: &[slot.reconfigure(Extension::group([
                go_language().utf16_extension(),
                wast_language().utf16_extension(),
            ]))],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    let go_open = go.find('(').unwrap();
    let go_close = go.rfind(')').unwrap();
    assert_eq!(pair(&switched, go_open), go_close);

    let detached = switched
        .prepare_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(Extension::default())],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert_eq!(pair(&detached, go_open), go_close - 2);
    assert_eq!(pair(&switched, go_open), go_close);
    assert_eq!(pair(&state, 0), wast_close);
}

#[test]
fn handle_removal_restores_ranges_and_foreign_nodes_cannot_activate_matches() {
    static FOREIGN: LazyLock<SyntaxTree> =
        LazyLock::new(|| parse_raw_utf16(&[40, 41], false).unwrap());
    let foreign =
        wast_language().with_node_props(&handles("App", "App", Arc::new(|_| Some(FOREIGN.root()))));
    let restored = foreign
        .with_node_props(&[UNIT_BRACKET_MATCHING_HANDLE.add(|row| row.is("App").then_some(None))]);
    let state = |language| {
        EditorState::new_with_extensions(
            TextInput::Units(&"(func) (func)".encode_utf16().collect::<Vec<_>>()),
            EditorSelection::single(0, 0),
            language,
        )
        .unwrap()
    };
    let probe = |state: &EditorState| {
        match_brackets(state, 1, Assoc::After, BracketConfig::default()).unwrap()
    };
    assert_eq!(probe(&state(foreign.utf16_extension())), None);
    assert_eq!(
        probe(&state(restored.utf16_extension())),
        Some(BracketMatch {
            start: 0..6,
            end: Some(7..13),
            matched: true,
        })
    );
}

fn encode(m: BracketMatch) -> Value {
    json!([
        [m.start.start, m.start.end],
        m.end.map(|range| [range.start, range.end]),
        m.matched,
    ])
}
