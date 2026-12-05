use std::{ops::Range, sync::Arc};

use codemirror_autocomplete::autocomplete::utf16::CompletionSource;
use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::language::{
    css::{CssTop, css_language, utf16 as css},
    less::{self, less_language},
    lezer::{ParseError, SyntaxNode},
    markdown::{
        MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser,
        markdown_code_catalog_utf16, markdown_syntax_utf16,
        markdown_utf16_with_code_language_resolver, markdown_utf16_with_code_languages,
    },
    sass::{self, SassDialect, SassTop, sass_language},
};
use codemirror_languages::language_data::{LanguageDescription, LoadInvocation, LoadSource};
use codemirror_state::{
    Assoc,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
    },
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/stylesheet_routes_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn unit_lines(value: &Value) -> Vec<Vec<u16>> {
    serde_json::from_value(value.clone()).unwrap()
}

fn index(value: &Value) -> usize {
    value.as_u64().unwrap() as usize
}

fn ranges(row: &Value) -> Vec<Range<usize>> {
    serde_json::from_value::<Vec<[usize; 2]>>(row["ranges"].clone())
        .unwrap()
        .into_iter()
        .map(|[from, to]| from..to)
        .collect()
}

fn node_rows(root: SyntaxNode<'_>) -> Value {
    let mut pending = vec![(0, root)];
    let mut nodes = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        nodes.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end,
            node.is_error()
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(nodes)
}

fn sass_dialect(name: &str) -> SassDialect {
    match name {
        "sass" => SassDialect::Indented,
        "scss" => SassDialect::Scss,
        _ => panic!("unknown dialect {name}"),
    }
}

#[test]
fn raw_ranges_match_pinned_trees_and_absolute_errors() {
    for row in rows().filter(|row| row["raw"].is_string()) {
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let selected = ranges(&row);
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let result = match row["dialect"].as_str().unwrap() {
                "less" => less::parse_raw_utf16_ranges(&units, &selected, strict),
                name => sass::parse_raw_utf16_ranges(
                    sass_dialect(name),
                    if row["top"] == "Styles" {
                        SassTop::Styles
                    } else {
                        SassTop::Sheet
                    },
                    &units,
                    &selected,
                    strict,
                ),
            };
            let actual = match result {
                Ok(tree) => {
                    assert!(!tree.has_incremental_state());
                    assert!(tree.configured_node_types().is_none());
                    json!({"nodes": node_rows(tree.root())})
                }
                Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
                Err(error) => panic!("{}: {error}", row["raw"]),
            };
            assert_eq!(actual, row[key], "{}: {key}", row["raw"]);
        }
    }
}

fn sources() -> [&'static CompletionSource; 3] {
    [
        css::css_completion_source(),
        less::utf16::less_completion_source(),
        sass::utf16::sass_completion_source(),
    ]
}

struct Oracle {
    samples: Vec<Vec<u16>>,
    style: Extension,
    options: Vec<Value>,
}

impl Oracle {
    fn load() -> Self {
        let mut iter = rows();
        let config = iter.next().unwrap();
        Self {
            samples: unit_lines(&config["samples"]),
            style: css::CssPropertySnapshot::from_style_keys(unit_lines(&config["keys"]))
                .extension(),
            options: iter
                .filter(|row| row["optionSet"].is_u64())
                .map(|row| row["items"].clone())
                .collect(),
        }
    }

    fn state(&self, lines: &Value, extension: Extension) -> EditorState {
        let lines = unit_lines(lines);
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            Extension::group([
                extension,
                self.style.clone(),
                StateConfig::default().with_line_separator(&[0x7c]).into(),
            ]),
        )
        .unwrap()
    }

    fn assert_query(&self, state: &EditorState, row: &Value, name: &str) {
        let pos = index(&row["pos"]);
        let sources = sources();
        for (i, side) in [Assoc::Before, Assoc::After].into_iter().enumerate() {
            let registered: Vec<_> = state
                .language_data_at::<CompletionSource>("autocomplete", pos, side)
                .unwrap()
                .iter()
                .map(|source| {
                    sources
                        .iter()
                        .position(|stock| Arc::ptr_eq(source, stock))
                        .unwrap()
                })
                .collect();
            let words: Vec<_> = state
                .language_data_at::<Vec<u16>>("wordChars", pos, side)
                .unwrap()
                .iter()
                .map(|units| String::from_utf16(units).unwrap())
                .collect();
            let comments: Vec<_> = state.language_data_at::<CommentTokens>("commentTokens", pos, side).unwrap()
                .into_iter().map(|tokens| {
                    let mut entry = json!({});
                    if let Some((open, close)) = tokens.block {
                        entry["block"] = json!({"open": String::from_utf16(&open).unwrap(), "close": String::from_utf16(&close).unwrap()});
                    }
                    if let Some(line) = tokens.line { entry["line"] = json!(String::from_utf16(&line).unwrap()); }
                    entry
                }).collect();
            let indent: Vec<_> = state
                .language_data_at::<fn(&[u16]) -> bool>("indentOnInput", pos, side)
                .unwrap()
                .iter()
                .map(|matches| {
                    ["\u{a0}}", "\r}", "\u{85}}", "} ", "x}"]
                        .map(|s| matches(&s.encode_utf16().collect::<Vec<_>>()))
                })
                .collect();
            assert_eq!(
                json!([registered, words, comments, indent]),
                row["data"][i],
                "{name} metadata at {pos} {side:?}"
            );
        }
        for (i, source) in sources.into_iter().enumerate() {
            for (j, explicit) in [false, true].into_iter().enumerate() {
                let expected = &row["results"][i][j];
                let got = source(state, pos, explicit).unwrap();
                let label = format!("{name} source {i}, at {pos}, explicit={explicit}");
                if expected.is_null() {
                    assert!(got.is_none(), "{label}");
                    continue;
                }
                let got = got.unwrap_or_else(|| panic!("no result: {label}"));
                assert_eq!(got.from, index(&expected["from"]), "{label}");
                assert_eq!(got.to, None, "{label}");
                assert!(got.filter, "{label}");
                assert!(got.commit_characters.is_empty(), "{label}");
                let options: Vec<_> = got
                    .options
                    .iter()
                    .map(|item| {
                        json!([
                            item.label,
                            String::from_utf16(item.kind.as_ref().unwrap()).unwrap(),
                            item.insert
                        ])
                    })
                    .collect();
                assert_eq!(
                    json!(options),
                    self.options[index(&expected["set"])],
                    "{label}"
                );
                let valid = got.valid_for.unwrap();
                let matches: Vec<_> = self
                    .samples
                    .iter()
                    .map(|units| valid(units, 0..units.len(), state))
                    .collect();
                assert_eq!(json!(matches), expected["valid"], "{label}");
            }
        }
    }
}

#[test]
fn standalone_manual_callbacks_use_configured_syntax_not_language_data() {
    let oracle = Oracle::load();
    for row in rows().filter(|row| row["direct"].is_string()) {
        let style_list = row["top"] == "Styles";
        let (syntax, support) = match row["dialect"].as_str().unwrap() {
            "css" => (
                css_language()
                    .configure(style_list.then_some(CssTop::Styles), None)
                    .utf16_extension(),
                css::css_completion_support(),
            ),
            "less" => (
                less_language().configure(false).utf16_extension(),
                less::utf16::less_completion_support(),
            ),
            name => (
                sass_language(sass_dialect(name))
                    .configure(style_list.then_some(SassTop::Styles), None)
                    .utf16_extension(),
                sass::utf16::sass_completion_support(),
            ),
        };
        let state = oracle.state(&row["lines"], Extension::group([syntax, support]));
        oracle.assert_query(&state, &row, row["direct"].as_str().unwrap());
    }
}

#[test]
fn preloaded_markdown_overlays_use_disjoint_unit_ranges_and_explicit_support() {
    let oracle = Oracle::load();
    for row in rows().filter(|row| row["fence"].is_string()) {
        let name = row["fence"].as_str().unwrap();
        let (parser, support) = if name == "less" {
            (
                MarkdownUnitCodeParser::Less(less_language().configure(true)),
                less::utf16::less_completion_support(),
            )
        } else {
            (
                MarkdownUnitCodeParser::Sass(
                    sass_language(sass_dialect(name)).configure(None, Some(true)),
                ),
                sass::utf16::sass_completion_support(),
            )
        };
        let config = MarkdownConfig {
            complete_html_tags: false,
            ..Default::default()
        };
        let named = if name == "less" {
            let description = LanguageDescription {
                name: "Less",
                aliases: &[],
                extensions: &["less"],
                filename: None,
                source: LoadSource {
                    module: "@codemirror/lang-less",
                    export: "less",
                    invocation: LoadInvocation::Call,
                },
            };
            let resolve = markdown_code_catalog_utf16([(description, parser)]);
            markdown_utf16_with_code_language_resolver(config, resolve, None)
        } else {
            markdown_utf16_with_code_languages(
                config,
                MarkdownUnitCodeConfig {
                    code_languages: Arc::new([(name.encode_utf16().collect(), parser)]),
                    default_code_language: None,
                },
            )
        };
        for (key, extension) in [
            ("bare", named.clone()),
            ("attached", Extension::group([named, support])),
        ] {
            let state = oracle.state(&row["lines"], extension);
            let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
            let [overlay] = syntax.code_overlays() else {
                panic!("{name}: missing code overlay")
            };
            assert_eq!(overlay.included_ranges(), ranges(&row), "{name}");
            assert_eq!(node_rows(overlay.root_in_source()), row["nodes"], "{name}");
            let queries = row[key].as_array().unwrap();
            for query in queries {
                oracle.assert_query(&state, query, name);
            }
            if key == "attached" {
                let pos = index(&queries[0]["pos"]);
                let source = sources()[if name == "less" { 1 } else { 2 }];
                let original = source(&state, pos, false).unwrap().unwrap();
                let prefix = [u16::from(b'!'), 0xdc00];
                let change = Change::new(0..0, state.to_text(&prefix).unwrap());
                let changes = ChangeSet::of(state.text().len(), [change]).unwrap();
                let edited = state.update(&changes, None).unwrap().state;
                let shifted = source(&edited, pos + prefix.len(), false).unwrap().unwrap();
                assert_eq!(shifted.from, original.from + prefix.len(), "{name}");
                assert_eq!(
                    shifted.options[0].label, original.options[0].label,
                    "{name}"
                );
                assert_eq!(
                    source(&state, pos, false).unwrap().unwrap().from,
                    original.from,
                    "{name}"
                );
            }
        }
    }
}
