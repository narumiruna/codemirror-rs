use codemirror_languages::language::{
    markdown::{
        commonmark_utf16_extension, extended_markdown_utf16_extension, markdown_utf16_extension,
    },
    utf16::{BracketConfig, BracketMatch, match_brackets},
};
use codemirror_state::{
    Assoc,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json};

#[test]
fn stock_markdown_html_matches_pinned_bracket_queries() {
    let mut rows = include_str!("fixtures/markdown_stock_html_brackets.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let provenance = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = provenance["packages"].as_array().unwrap();
    for name in [
        "@codemirror/language",
        "@codemirror/lang-html",
        "@codemirror/lang-markdown",
        "@lezer/common",
        "@lezer/html",
        "@lezer/markdown",
    ] {
        assert!(packages.iter().any(|package| package["name"] == name));
    }
    for package in packages {
        let expected = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|table| manifest[table].as_array().unwrap())
            .find(|pin| pin["name"] == package["name"])
            .unwrap();
        for key in ["version", "integrity"] {
            assert_eq!(package[key], expected[key], "{} {key}", package["name"]);
        }
    }

    let mut mismatches = Vec::new();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let stock = markdown_utf16_extension();
        let extensions = match row["mode"].as_str().unwrap() {
            "stock" => stock,
            "commonmarkFirst" => Extension::group([commonmark_utf16_extension(), stock]),
            "extendedFirst" => Extension::group([extended_markdown_utf16_extension(), stock]),
            mode => panic!("unexpected mode {mode}"),
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            extensions,
        )
        .unwrap();
        for query in row["queries"].as_array().unwrap() {
            let brackets: Vec<u16> = serde_json::from_value(query["brackets"].clone()).unwrap();
            let max_scan_distance = usize::try_from(query["distance"].as_u64().unwrap()).unwrap();
            let config = BracketConfig {
                brackets: &brackets,
                max_scan_distance,
                ..BracketConfig::default()
            };
            let mut expected = query["matches"].as_array().unwrap().iter().peekable();
            for at in 0..=text.len() {
                for (side, dir) in [(Assoc::Before, -1), (Assoc::After, 1)] {
                    let actual = match_brackets(&state, at, side, config)
                        .unwrap()
                        .map(|found| {
                            json!([
                                at,
                                dir,
                                [found.start.start, found.start.end],
                                found.end.map(|end| [end.start, end.end]),
                                found.matched
                            ])
                        });
                    let pinned = expected.next_if(|m| m[0] == at && m[1] == dir).cloned();
                    if actual != pinned {
                        mismatches.push(format!(
                            "{name} {at} {side:?} {config:?}: Rust {actual:?}; pinned {pinned:?}"
                        ));
                    }
                }
            }
            assert!(expected.next().is_none(), "{name}: unread pinned matches");
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn bracket_queries_use_the_current_published_overlay() {
    let slot = Compartment::new();
    let units: Vec<_> = "<div>😀</div>".encode_utf16().collect();
    let text = Text::from_lines(&[&units]).unwrap();
    let stock = markdown_utf16_extension();
    let original = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        slot.of(stock.clone()),
    )
    .unwrap();
    let query = |state: &EditorState| {
        match_brackets(state, 2, Assoc::After, BracketConfig::default()).unwrap()
    };
    let paired = Some(BracketMatch {
        start: 1..4,
        end: Some(9..12),
        matched: true,
    });
    assert_eq!(query(&original), paired);

    // Delete the low surrogate and the closing tag in one accepted edit.
    let changes = ChangeSet::of(text.len(), [Change::new(6..13, Text::default())]).unwrap();
    let edited = original
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&changes)),
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert_eq!(edited.text().to_units()[5..], [0xd83d]);
    assert_eq!(query(&original), paired);
    assert_eq!(
        query(&edited),
        Some(BracketMatch {
            start: 1..4,
            end: None,
            matched: false,
        })
    );

    let parser_only = Extension::group([extended_markdown_utf16_extension(), stock]);
    let switched = edited
        .prepare_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(parser_only)],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert_eq!(query(&switched), None);
}
