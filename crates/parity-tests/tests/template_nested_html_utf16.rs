use std::ops::Range;

use codemirror_rs::{
    Assoc, LanguageData,
    autocomplete::utf16::completion_sources_at,
    language::{
        css::css_language,
        html::html_language,
        javascript::{JavascriptOptions, javascript_language},
        jinja::{jinja_language, jinja_syntax_utf16, jinja_utf16_extension},
        lezer::{SyntaxNode, unit_highlight_snapshot},
        liquid::{liquid_language, liquid_syntax_utf16, liquid_utf16_extension},
        php::{php_language, php_syntax_utf16, php_utf16_extension},
        utf16::{
            BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
        },
    },
    utf16::{EditorSelection, EditorState, Extension, Text, TextInput},
};
use serde_json::{Value, json};

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn spans(ranges: impl IntoIterator<Item = Range<usize>>) -> Value {
    json!(ranges.into_iter().map(span).collect::<Vec<_>>())
}

fn rows(node: SyntaxNode<'_>, depth: usize, output: &mut Vec<Value>) {
    let [from, to] = span(node.range());
    output.push(json!([depth, node.name(), from, to]));
    for child in node.children() {
        rows(child, depth + 1, output);
    }
}

#[test]
fn replays_mounted_stock_children_over_sparse_template_html() {
    for row in include_str!("fixtures/template_nested_html_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let grammar = row["grammar"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let (outer, outer_data) = match grammar {
            "php" => (
                php_utf16_extension(),
                php_language().utf16_data(LanguageData::default().with("probe", 'O')),
            ),
            "jinja" | "liquid" => {
                let lang = if grammar == "jinja" {
                    jinja_language()
                } else {
                    liquid_language()
                };
                (
                    if grammar == "jinja" {
                        jinja_utf16_extension()
                    } else {
                        liquid_utf16_extension()
                    },
                    lang.utf16_data(LanguageData::default().with("probe", 'O')),
                )
            }
            _ => unreachable!(),
        };
        let html = html_language();
        let css = css_language();
        let js = javascript_language(JavascriptOptions::default());
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                outer,
                outer_data,
                html.utf16_data(LanguageData::default().with("probe", 'H')),
                css.utf16_data(LanguageData::default().with("probe", 'C')),
                js.utf16_data(LanguageData::default().with("probe", 'J')),
            ]),
        )
        .unwrap();
        let php = php_syntax_utf16(&state).unwrap();
        let template = jinja_syntax_utf16(&state)
            .unwrap()
            .or(liquid_syntax_utf16(&state).unwrap());
        let (outer_regions, ranges, mounts) = if let Some(php) = php.as_deref() {
            let overlay = php.html().unwrap();
            (
                php_language().find_regions_utf16(&state).unwrap(),
                overlay.ranges(),
                overlay.mounts(),
            )
        } else {
            let overlay = template.as_deref().unwrap().html_overlay().unwrap();
            let lang = if grammar == "jinja" {
                jinja_language()
            } else {
                liquid_language()
            };
            (
                lang.find_regions_utf16(&state).unwrap(),
                overlay.included_ranges(),
                overlay.mounts(),
            )
        };
        assert_eq!(spans(ranges.iter().cloned()), row["ranges"], "{grammar}");
        let expected = row["mounts"].as_array().unwrap();
        assert_eq!(mounts.len(), expected.len(), "{grammar} mount count");
        let paint = unit_highlight_snapshot(&state).unwrap().unwrap();
        for (mount, expected) in mounts.iter().zip(expected) {
            let mut nodes = Vec::new();
            rows(
                mount.tree().root_at(mount.range().start).unwrap(),
                0,
                &mut nodes,
            );
            assert_eq!(
                json!(nodes),
                expected["nodes"],
                "{grammar} at {:?}",
                mount.range()
            );
            for part in mount
                .included_ranges()
                .iter()
                .filter(|part| !part.is_empty())
            {
                assert_eq!(
                    paint.highlight_context(part.clone()),
                    mount.tree().highlight_context()
                );
            }
            for pair in mount.included_ranges().windows(2) {
                assert_ne!(
                    paint.highlight_context(pair[0].end..pair[1].start),
                    mount.tree().highlight_context()
                );
            }
        }
        assert_eq!(
            json!([
                spans(outer_regions),
                spans(html.find_regions_utf16(&state).unwrap()),
                spans(css.find_regions_utf16(&state).unwrap()),
                spans(js.find_regions_utf16(&state).unwrap()),
            ]),
            row["regions"],
            "{grammar} regions"
        );
        let mut styled = vec!['-'; doc.len()];
        for highlight in paint.highlights(0..doc.len()).unwrap() {
            let kind = if highlight
                .tags
                .iter()
                .any(|tag| tag.name() == "string" && tag.modifiers().is_empty())
            {
                's'
            } else if highlight
                .tags
                .iter()
                .any(|tag| tag.name() == "propertyName" && tag.modifiers().is_empty())
            {
                'p'
            } else {
                continue;
            };
            for at in highlight.range {
                if mounts.iter().any(|mount| {
                    mount
                        .included_ranges()
                        .iter()
                        .any(|part| part.contains(&at))
                }) {
                    styled[at] = kind;
                }
            }
        }
        assert_eq!(
            styled.iter().collect::<String>(),
            row["paint"].as_str().unwrap(),
            "{grammar} paint"
        );
        let mut expected = row["data"].as_str().unwrap().chars();
        for at in 0..=doc.len() {
            for side in [Assoc::Before, Assoc::After] {
                let expected = expected.next().unwrap();
                let data = state.language_data_at::<char>("probe", at, side).unwrap();
                assert_eq!(
                    data.first().copied().unwrap_or('-'),
                    expected,
                    "{grammar} {at} {side:?}"
                );
                assert!(data.len() <= 1, "{grammar} at {at}, {side:?}");
                assert_eq!(
                    html.is_active_at_utf16(&state, at, side).unwrap(),
                    expected == 'H'
                );
                assert_eq!(
                    css.is_active_at_utf16(&state, at, side).unwrap(),
                    expected == 'C'
                );
                assert_eq!(
                    js.is_active_at_utf16(&state, at, side).unwrap(),
                    expected == 'J'
                );
            }
        }
        assert!(expected.next().is_none());
        for probe in row["completion"].as_array().unwrap() {
            let at = probe["at"].as_u64().unwrap() as usize;
            let sources = completion_sources_at(&state, at).unwrap();
            let expected = probe["options"].as_array().unwrap();
            assert_eq!(sources.len(), expected.len(), "{grammar} sources at {at}");
            for (source, expected) in sources.iter().zip(expected) {
                let options = source(&state, at, true).unwrap().map(|result| {
                    json!([
                        result.from,
                        result.to,
                        result
                            .options
                            .iter()
                            .map(|item| &item.label)
                            .collect::<Vec<_>>()
                    ])
                });
                assert!(json!(options) == *expected, "{grammar} completion at {at}");
            }
        }
        let context = IndentContext::new(&state, IndentOptions::default()).unwrap();
        for probe in row["services"].as_array().unwrap() {
            let at = probe["at"].as_u64().unwrap() as usize;
            let line = doc
                .line(probe["line"].as_u64().unwrap() as usize)
                .unwrap()
                .range;
            let side = if probe["side"] == -1 {
                Assoc::Before
            } else {
                Assoc::After
            };
            let bracket = match_brackets(&state, at, side, BracketConfig::default())
                .unwrap()
                .map(|found| json!([span(found.start), found.end.map(span), found.matched]));
            assert_eq!(
                json!(bracket),
                probe["bracket"],
                "{grammar} bracket at {at}"
            );
            assert_eq!(
                json!(get_indentation(&context, at).unwrap()),
                probe["indent"],
                "{grammar} indent at {at}"
            );
            assert_eq!(
                json!(foldable(&state, line).map(span)),
                probe["fold"],
                "{grammar} fold at {at}"
            );
        }
    }
}
