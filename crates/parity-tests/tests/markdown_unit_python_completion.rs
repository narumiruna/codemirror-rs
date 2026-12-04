//! Replay the offline Python and Markdown completion oracle in UTF-16 units.

use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    Assoc,
    autocomplete::utf16::{
        CompletionSource, CompletionSourceSession, PickedCompletion, completion_sources_at,
        picked_completion,
    },
    language::{
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser, markdown_syntax_utf16,
            markdown_utf16_with_code_languages,
        },
        python::{
            python_language, python_syntax_utf16,
            utf16::{global_completion_source, local_completion_source, python_completion_support},
        },
    },
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionSpec,
    },
};
use serde_json::{Value, json};

fn direct() -> [&'static CompletionSource; 2] {
    [local_completion_source(), global_completion_source()]
}

fn option(item: &PickedCompletion) -> Value {
    let string = |units: &Option<Vec<u16>>| {
        units
            .as_deref()
            .map(|units| String::from_utf16(units).unwrap())
    };
    json!([
        item.label,
        string(&item.kind),
        string(&item.detail),
        item.snippet.is_some()
    ])
}

fn probe(state: &EditorState, row: &Value, supported: bool) {
    let at = serde_json::from_value(row["at"].clone()).unwrap();
    let label = &row["name"];
    let sources = direct();
    let registered = |found: &[CompletionSource]| {
        found
            .iter()
            .map(|source| {
                sources
                    .iter()
                    .position(|candidate| Arc::ptr_eq(candidate, source))
                    .unwrap()
            })
            .collect::<Vec<_>>()
    };
    for (index, side) in [Assoc::Before, Assoc::After].into_iter().enumerate() {
        let found = state
            .language_data_at::<CompletionSource>("autocomplete", at, side)
            .unwrap();
        let want = if supported {
            row["registered"][index].clone()
        } else {
            json!([])
        };
        assert_eq!(json!(registered(&found)), want, "{label} {side:?}");
        if side == Assoc::Before {
            assert_eq!(
                registered(&completion_sources_at(state, at).unwrap()),
                registered(&found)
            );
        }
    }
    for (index, explicit) in [false, true].into_iter().enumerate() {
        let got = sources.map(|source| {
            let Some(result) = source(state, at, explicit).unwrap() else {
                return Value::Null;
            };
            assert_eq!(result.ready(at).range, result.from..at);
            assert!(result.valid_for.is_some() && result.commit_characters.is_empty());
            let options = if Arc::ptr_eq(source, global_completion_source()) {
                json!("catalog")
            } else {
                json!(
                    result
                        .options
                        .iter()
                        .map(|item| option(item))
                        .collect::<Vec<_>>()
                )
            };
            json!([result.from, result.to, result.filter, options])
        });
        assert_eq!(
            json!(got),
            row["results"][index],
            "{label} explicit={explicit}"
        );
    }
}

fn host(parser: bool) -> Extension {
    markdown_utf16_with_code_languages(
        MarkdownConfig {
            complete_html_tags: false,
            ..Default::default()
        },
        MarkdownUnitCodeConfig {
            code_languages: if parser {
                Arc::new([(
                    "python".encode_utf16().collect(),
                    MarkdownUnitCodeParser::Python(python_language().clone()),
                )])
            } else {
                Arc::default()
            },
            ..Default::default()
        },
    )
}

#[test]
fn mounted_python_queries_and_positional_sources_match_the_pin() {
    let mut rows = include_str!("fixtures/markdown_unit_python_completion.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    let want = setup["packages"].as_array().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    for (name, version) in [
        ("@codemirror/lang-python", "6.2.1"),
        ("@codemirror/lang-markdown", "6.5.2"),
    ] {
        assert!(want.iter().any(|pin| pin[0] == name && pin[1] == version));
    }
    for entry in want {
        let pin = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|table| manifest[table].as_array().unwrap())
            .find(|pin| pin["name"] == entry[0])
            .unwrap();
        assert_eq!([&entry[1], &entry[2]], [&pin["version"], &pin["integrity"]]);
    }

    let caret = serde_json::from_value(setup["caret"].clone()).unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(setup["lines"].clone()).unwrap();
    let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let open = |extensions| {
        EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(caret, caret),
            Extension::group([
                StateConfig::default().with_line_separator(&[58, 58]).into(),
                extensions,
            ]),
        )
        .unwrap()
    };
    let slot = Compartment::new();
    let parser_only = open(Extension::group([
        host(true),
        slot.of(Extension::default()),
    ]));
    let no_parser = open(Extension::group([host(false), python_completion_support()]));
    let reconfigure = |state: &EditorState, support| {
        state
            .prepare_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(support)],
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state
    };
    let supported = reconfigure(&parser_only, python_completion_support());
    let cleared = reconfigure(&supported, Extension::default());
    let snapshot = markdown_syntax_utf16(&parser_only).unwrap().unwrap();
    assert_eq!(snapshot.code_overlays().len(), 1);
    assert!(snapshot.code_overlays()[0].included_ranges().len() > 1);
    assert!(
        markdown_syntax_utf16(&no_parser)
            .unwrap()
            .unwrap()
            .code_overlays()
            .is_empty()
    );
    for state in [&parser_only, &supported, &cleared] {
        assert!(Arc::ptr_eq(
            &snapshot,
            &markdown_syntax_utf16(state).unwrap().unwrap()
        ));
        assert!(python_syntax_utf16(state).unwrap().is_none());
    }

    let query_local = |state, at| {
        local_completion_source()(state, at, false)
            .unwrap()
            .unwrap()
            .options
    };
    let before_options = query_local(&parser_only, caret);
    let assert_same_options = |state| {
        let options = query_local(state, caret);
        assert_eq!(before_options.len(), options.len());
        assert!(
            before_options
                .iter()
                .zip(options.iter())
                .all(|(a, b)| Arc::ptr_eq(a, b))
        );
    };
    assert_same_options(&supported);
    let global = global_completion_source()(&supported, caret, false)
        .unwrap()
        .unwrap();
    assert_eq!(
        json!(
            global
                .options
                .iter()
                .map(|item| option(item))
                .collect::<Vec<_>>()
        ),
        setup["catalog"]
    );
    let mut pick = None;
    for row in rows {
        match row["mode"].as_str() {
            Some("mounted") => {
                probe(&supported, &row, true);
                for state in [&parser_only, &cleared] {
                    probe(state, &row, false);
                }
            }
            Some("no parser") => probe(&no_parser, &row, true),
            None if row.get("pick").is_some() => assert!(pick.replace(row).is_none()),
            _ => panic!("unexpected oracle row {row}"),
        }
    }

    // Accept an item from the actual registered sources, not an artificial result.
    let pick = pick.unwrap();
    let session = |state| {
        CompletionSourceSession::new(state, Default::default(), |a, b| a.label.cmp(b.label))
            .unwrap()
    };
    for state in [&parser_only, &no_parser, &cleared] {
        assert!(!session(state).start_completion(Duration::ZERO));
    }
    let mut session = session(&supported);
    assert!(session.start_completion(Duration::ZERO));
    assert!(session.poll(Duration::from_millis(50)).unwrap());
    let ready = session.ready().unwrap();
    let row = ready
        .rows()
        .iter()
        .find(|row| option(&row.item) == pick["pick"])
        .unwrap();
    assert_eq!(json!([row.range.start, row.range.end]), pick["range"]);
    assert!(ready.accept(&cleared, row).unwrap().is_none());
    let tr = ready
        .accept(&supported, row)
        .unwrap()
        .unwrap()
        .apply()
        .unwrap();
    let next = &tr.state;
    let selection = next.selection().main();
    assert_eq!(json!(next.text().to_lines()), pick["lines"]);
    assert_eq!(
        json!([selection.anchor(), selection.head()]),
        pick["selection"]
    );
    assert_eq!(
        json!([
            tr.annotation(picked_completion()) == Some(row.item.as_ref()),
            tr.is_user_event("input.complete"),
            tr.scroll_into_view
        ]),
        pick["flags"]
    );
    assert!(!Arc::ptr_eq(
        &snapshot,
        &markdown_syntax_utf16(next).unwrap().unwrap()
    ));
    probe(next, &pick["probe"], true);
    assert_eq!(supported.text(), &doc);
    assert_same_options(&supported);
    assert_same_options(&cleared);
}
