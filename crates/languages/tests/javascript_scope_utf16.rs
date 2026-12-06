//! Replay the offline `@codemirror/lang-javascript` scope completion oracle.

use std::sync::Arc;

use codemirror_autocomplete::autocomplete::utf16::{
    CompletionSource, CompletionSourceResult, apply_completion, completion_sources_at,
};
use codemirror_languages::language::{
    html::html_language,
    javascript::{
        JavascriptOptions, JavascriptScope, JavascriptScopeProperty,
        JavascriptScopeValue::{Function, Object, Unavailable, Value as Plain},
        javascript_language,
        utf16::{completion_path, scope_completion_source},
    },
    markdown::{
        MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser,
        markdown_utf16_with_code_languages,
    },
};
use codemirror_state::{
    LanguageData,
    utf16::{ChangeSpec, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput},
};
use serde_json::{Value, json};

fn source() -> CompletionSource {
    let property = |name, value| JavascriptScopeProperty { name, value };
    let leaf = JavascriptScope {
        properties: &[
            property("read", Function(None)),
            property("Ready", Function(None)),
            property("done", Plain),
        ],
        prototypes: &[],
    };
    let helper = JavascriptScope {
        properties: &[property("read", Function(None))],
        prototypes: &[],
    };
    let env = JavascriptScope {
        properties: &[
            property("sub", Object(&leaf)),
            property("Store", Function(None)),
            property("start", Function(None)),
            property("price", Plain),
            property("𐐀tag", Plain),
        ],
        prototypes: &[
            &[
                property("price", Function(None)),
                property("load", Function(None)),
                property("old", Plain),
            ],
            &[property("last", Plain), property("load", Plain)],
        ],
    };
    let name = String::from("env");
    scope_completion_source(&JavascriptScope {
        properties: &[
            property(&name, Object(&env)),
            property("Helper", Function(Some(&helper))),
            property("run", Function(None)),
            property("blocked", Plain),
            property("$base", Plain),
            property("a-b", Plain),
            property("¡no", Plain),
            property("\u{ffdd}no", Plain),
            property("masked", Unavailable),
        ],
        prototypes: &[
            &[
                property("env", Object(&leaf)),
                property("blocked", Object(&leaf)),
                property("masked", Object(&leaf)),
                property("inherited", Object(&env)),
                property("Run", Function(None)),
            ],
            &[property("ancient", Plain), property("env", Object(&leaf))],
        ],
    })
}

fn markdown() -> Extension {
    let code_languages = [
        ("js", JavascriptOptions::default()),
        (
            "tsx",
            JavascriptOptions {
                jsx: true,
                typescript: true,
            },
        ),
    ];
    markdown_utf16_with_code_languages(
        MarkdownConfig::default(),
        MarkdownUnitCodeConfig {
            code_languages: code_languages
                .map(|(name, options)| {
                    (
                        name.encode_utf16().collect(),
                        MarkdownUnitCodeParser::Javascript(javascript_language(options).clone()),
                    )
                })
                .into(),
            default_code_language: None,
        },
    )
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn result(
    result: Option<CompletionSourceResult>,
    state: &EditorState,
    validity: &[Vec<u16>],
) -> Value {
    let Some(result) = result else {
        return Value::Null;
    };
    let options: Vec<_> = result
        .options
        .iter()
        .map(|option| {
            let kind = String::from_utf16(option.kind.as_deref().unwrap()).unwrap();
            json!([option.label, kind, option.boost])
        })
        .collect();
    let valid = result.valid_for.unwrap();
    let tests: Vec<_> = validity
        .iter()
        .map(|units| valid(units, 0..units.len(), state))
        .collect();
    json!([result.from, result.to, result.filter, options, tests])
}

#[test]
fn direct_and_mounted_scope_match_the_pin() {
    let mut rows = include_str!("fixtures/javascript_scope_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    assert!(
        rows.next().unwrap()["archives"]
            .as_array()
            .unwrap()
            .iter()
            .any(|archive| {
                archive[0] == "@codemirror/lang-javascript" && archive[1] == "6.2.5"
            })
    );
    let validity: Vec<_> = rows.next().unwrap()["validity"]
        .as_array()
        .unwrap()
        .iter()
        .map(units)
        .collect();
    let source = source();
    let js = javascript_language(JavascriptOptions::default());
    let mut differences = Vec::new();
    for row in rows {
        let lines: Vec<_> = row["lines"].as_array().unwrap().iter().map(units).collect();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                match row["mode"].as_str().unwrap() {
                    "js" => js.utf16_extension(),
                    "html" => html_language().with_stock_mounts().utf16_extension(),
                    "markdown" => markdown(),
                    mode => panic!("unknown replay mode: {mode}"),
                },
                js.utf16_data(LanguageData::default().with("autocomplete", source.clone())),
                StateConfig::new(&units(&row["separator"]), false).into(),
            ]),
        )
        .unwrap();
        for check in row["checks"].as_array().unwrap() {
            let pos = check["pos"].as_u64().unwrap() as usize;
            let sources = completion_sources_at(&state, pos).unwrap();
            let registered = sources
                .iter()
                .any(|candidate| Arc::ptr_eq(&source, candidate));
            assert_eq!(
                json!(registered),
                check["registered"],
                "{} at {pos}",
                row["name"]
            );
            for (i, explicit) in [false, true].into_iter().enumerate() {
                let path = completion_path(&state, pos, explicit)
                    .unwrap()
                    .map(|query| json!([query.path, query.name]));
                let actual = json!({"path": path, "result": result(source(&state, pos, explicit).unwrap(), &state, &validity)});
                if actual != check["queries"][i] {
                    differences.push(format!(
                        "{} at {pos} (explicit={explicit}):\nactual   {actual}\nexpected {}",
                        row["name"], check["queries"][i]
                    ));
                }
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

fn state(doc: &Text, position: usize, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(position, position),
        extension,
    )
    .unwrap()
}

#[test]
fn scope_pick_uses_the_exact_unit_range_even_if_it_splits_a_pair() {
    let doc = Text::from_lines(&[
        &[34, 0xd83d, 0xde00, 34, 59],
        &[119, 111, 114, 100, 115, 88, 59],
    ])
    .unwrap();
    let pos = 8;
    let js = javascript_language(JavascriptOptions::default());
    let state = state(
        &doc,
        pos,
        Extension::group([
            js.utf16_extension(),
            StateConfig::new(&[58, 58], false).into(),
        ]),
    );
    let result = source()(&state, pos, false).unwrap().unwrap();
    let range = result.ready(pos).range;
    assert_eq!(range, 2..8);
    assert!(!result.is_valid_for(&state, range.clone()).unwrap());
    let picked = &result.options[0];
    let transaction = apply_completion(&state, range, &picked.as_completion())
        .unwrap()
        .unwrap();
    assert_eq!(
        transaction.state().unwrap().text().to_units(),
        [34, 0xd83d, 101, 110, 118, 114, 100, 115, 88, 59]
    );
}

#[test]
fn scope_source_uses_edited_syntax_and_reuses_owned_items_for_aliases() {
    let source = source();
    let js = javascript_language(JavascriptOptions::default());
    let doc = Text::from_units(&"env.pr".encode_utf16().collect::<Vec<_>>()).unwrap();
    let state = state(&doc, doc.len(), js.utf16_extension());
    let get = |state: &EditorState| source(state, state.text().len(), false).unwrap().unwrap();
    let first = get(&state);
    let name: Vec<_> = "inherited".encode_utf16().collect();
    let edited = state
        .update_specs(
            &[ChangeSpec {
                range: 0..3,
                insert: TextInput::Units(&name),
            }],
            None,
        )
        .unwrap()
        .state;
    let second = get(&edited);
    assert_eq!((first.from, second.from), (4, 10));
    assert!(Arc::ptr_eq(&first.options, &second.options));
}

#[test]
fn scope_stays_in_configured_markdown_code_segments() {
    let source = source();
    let js = javascript_language(JavascriptOptions::default());
    let input: Vec<_> = "env.x\n\n> ```js\n> env.x\n> env.x\n> ```\n\n```text\nenv.x\n```"
        .encode_utf16()
        .collect();
    let doc = Text::from_units(&input).unwrap();
    let state = state(
        &doc,
        0,
        Extension::group([
            markdown(),
            js.utf16_data(LanguageData::default().with("autocomplete", source.clone())),
        ]),
    );
    // Prose, fence info, the second quote prefix, the closing fence, and
    // an unconfigured fence do not acquire JavaScript scope completion.
    for (line, column) in [(1, 5), (3, 7), (5, 1), (6, 4), (9, 5)] {
        let pos = doc.line(line).unwrap().range.start + column;
        assert!(
            !completion_sources_at(&state, pos)
                .unwrap()
                .iter()
                .any(|candidate| Arc::ptr_eq(&source, candidate))
        );
        assert!(
            source(&state, pos, true).unwrap().is_none(),
            "{line}:{column}"
        );
    }
}

#[test]
fn scope_does_not_cross_unavailable_paths_or_leave_active_javascript() {
    let source = source();
    let js = javascript_language(JavascriptOptions::default());
    let html = html_language().with_stock_mounts();
    for (text, extension) in [
        ("masked.x", js.utf16_extension()),
        ("run.x", js.utf16_extension()),
        ("env.x", Extension::default()),
        ("<style>.x</style>", html.utf16_extension()),
        ("<p>env.x</p>", html.utf16_extension()),
    ] {
        let doc = Text::from_units(&text.encode_utf16().collect::<Vec<_>>()).unwrap();
        let at = text.find(".x").unwrap() + 2;
        let state = state(&doc, at, extension);
        assert!(source(&state, at, true).unwrap().is_none(), "{text}");
        assert!(
            completion_path(&state, doc.len() + 1, true)
                .unwrap()
                .is_none()
        );
    }
}
