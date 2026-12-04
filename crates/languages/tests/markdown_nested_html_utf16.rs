use std::ops::Range;

use codemirror_autocomplete::autocomplete::{
    brackets::utf16::{close_brackets, insert_bracket},
    utf16::completion_sources_at,
};
use codemirror_commands::utf16::{CommentTokens, insert_newline_and_indent};
use codemirror_languages::language::{
    css::css_language,
    html::html_language,
    javascript::{JavascriptOptions, javascript_language},
    lezer::{ParseError, SyntaxNode, cursor_lr_syntax_utf16, unit_highlight_snapshot},
    markdown::{
        markdown_data_facet_utf16, markdown_syntax_utf16, markdown_utf16_extension,
        select_markdown_parent_syntax_utf16,
    },
    utf16::{
        BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
    },
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        EditorSelection, EditorState, Extension, Text, TextInput, TransactionPlan, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn node_rows(node: SyntaxNode<'_>, depth: usize, rows: &mut Vec<Value>) {
    let range = node.range();
    rows.push(json!([
        depth,
        node.term(),
        node.name(),
        range.start,
        range.end
    ]));
    for node in node.children() {
        node_rows(node, depth + 1, rows);
    }
}

#[test]
fn script_work_limit_keeps_html_and_the_next_mount() {
    let script = "a".repeat((1 << 20) + 1);
    let js = javascript_language(JavascriptOptions::default());
    assert!(matches!(
        js.parse_utf16(&script.encode_utf16().collect::<Vec<_>>()),
        Err(ParseError::LimitExceeded { .. })
    ));
    let lines: Vec<Vec<u16>> = [
        "<script>",
        script.as_str(),
        "</script>",
        "",
        "<style>p{color:red}</style>",
    ]
    .iter()
    .map(|line| line.encode_utf16().collect())
    .collect();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        markdown_utf16_extension(),
    )
    .unwrap();
    let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
    let overlays = syntax.html_overlays().unwrap();
    assert_eq!(overlays.len(), 2);
    assert!(overlays[0].mounts().is_empty());
    assert_eq!(overlays[1].mounts().len(), 1);
    assert!(js.find_regions_utf16(&state).unwrap().is_empty());
    assert_eq!(
        css_language().find_regions_utf16(&state).unwrap(),
        [overlays[1].mounts()[0].range()]
    );
    assert_eq!(state.text(), &text);
}

#[test]
fn stock_markdown_mounts_html_children() {
    let mut rows = include_str!("fixtures/markdown_nested_html_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let packages = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = packages["packages"].as_array().unwrap();
    for expected in [
        "@codemirror/lang-markdown",
        "@codemirror/lang-css",
        "@codemirror/lang-javascript",
        "@codemirror/lang-html",
    ] {
        assert!(packages.iter().any(|pin| pin["name"] == expected));
    }
    for package in packages {
        let pin = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|table| manifest[table].as_array().unwrap())
            .find(|pin| pin["name"] == package["name"])
            .unwrap();
        for key in ["version", "integrity"] {
            assert_eq!(package[key], pin[key], "{} {key}", package["name"]);
        }
    }
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let html = html_language();
        let css = css_language();
        let js = javascript_language(JavascriptOptions::default());
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            Extension::group([
                markdown_utf16_extension(),
                close_brackets(),
                markdown_data_facet_utf16().of_utf16(LanguageData::default().with("probe", "M")),
                html.utf16_data(LanguageData::default().with("probe", "H")),
                css.utf16_data(LanguageData::default().with("probe", "C")),
                js.utf16_data(LanguageData::default().with("probe", "J")),
            ]),
        )
        .unwrap();
        let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
        let paint = unit_highlight_snapshot(&state).unwrap().unwrap();
        let mounts: Vec<_> = syntax
            .html_overlays()
            .unwrap()
            .iter()
            .flat_map(|html| html.mounts())
            .map(|mount| {
                let range = mount.range();
                assert_eq!(mount.text(), &text.slice(range.clone()).unwrap());
                for part in mount.included_ranges() {
                    assert_eq!(
                        paint.highlight_context(part.clone()),
                        mount.tree().highlight_context(),
                        "{name} highlight scope"
                    );
                }
                if mount.included_ranges().len() > 1 {
                    assert!(
                        paint.highlight_context(range.clone()).is_none(),
                        "{name} mixed child and quote scope"
                    );
                }
                let mut nodes = Vec::new();
                node_rows(mount.tree().root_at(range.start).unwrap(), 0, &mut nodes);
                let included: Vec<_> = mount.included_ranges().iter().cloned().map(span).collect();
                json!({"range": span(range), "included": included, "nodes": nodes})
            })
            .collect();
        assert_eq!(json!(mounts), row["mounts"], "{name} mounts");
        let regions = [
            css.find_regions_utf16(&state).unwrap(),
            js.find_regions_utf16(&state).unwrap(),
        ];
        assert_eq!(
            json!(regions.map(|list| list.into_iter().map(span).collect::<Vec<_>>())),
            row["regions"],
            "{name} regions"
        );
        let mut data = row["data"].as_str().unwrap().chars();
        for at in 0..=text.len() {
            for side in [Assoc::Before, Assoc::After] {
                let expected = data.next().unwrap();
                let effective = if expected == 'X' { 'J' } else { expected };
                let probe = state.language_data_at::<&str>("probe", at, side).unwrap();
                assert_eq!(
                    probe,
                    [effective.to_string().as_str()],
                    "{name} data {at} {side:?}"
                );
                assert_eq!(
                    html.is_active_at_utf16(&state, at, side).unwrap(),
                    effective == 'H'
                );
                assert_eq!(
                    css.is_active_at_utf16(&state, at, side).unwrap(),
                    effective == 'C'
                );
                assert_eq!(
                    js.is_active_at_utf16(&state, at, side).unwrap(),
                    effective == 'J'
                );
                let jsx = state
                    .language_data_at::<CommentTokens>("commentTokens", at, side)
                    .unwrap()
                    .first()
                    .and_then(|tokens| tokens.block.as_ref())
                    .is_some_and(|(open, _)| open == &[123, 47, 42]);
                assert_eq!(jsx, expected == 'X', "{name} comment data {at} {side:?}");
            }
        }
        assert!(data.next().is_none());
        let mut tags: Vec<(usize, usize, String)> = Vec::new();
        for item in paint.highlights(0..text.len()).unwrap() {
            let names = item
                .tags
                .iter()
                .map(|tag| {
                    let mut name = tag.name().to_owned();
                    for modifier in tag.modifiers() {
                        name.push_str(&format!(".{modifier:?}").to_ascii_lowercase());
                    }
                    name
                })
                .collect::<Vec<_>>()
                .join(" ");
            if let Some(last) = tags
                .last_mut()
                .filter(|last| last.1 == item.range.start && last.2 == names)
            {
                last.1 = item.range.end;
            } else {
                tags.push((item.range.start, item.range.end, names));
            }
        }
        assert_eq!(json!(tags), row["highlights"], "{name} highlights");
        let folds: Vec<_> = (1..=text.line_count())
            .map(|n| foldable(&state, text.line(n).unwrap().range).map(span))
            .collect();
        assert_eq!(json!(folds), row["folds"], "{name} folds");
        let context = IndentContext::new(&state, IndentOptions::default()).unwrap();
        for query in row["indent"].as_array().unwrap() {
            let at = query[0].as_u64().unwrap() as usize;
            assert_eq!(
                json!(get_indentation(&context, at).unwrap()),
                query[1],
                "{name} indent {at}"
            );
        }
        let mut brackets = Vec::new();
        for at in 0..=text.len() {
            for (side, dir) in [(Assoc::Before, -1), (Assoc::After, 1)] {
                if let Some(found) =
                    match_brackets(&state, at, side, BracketConfig::default()).unwrap()
                {
                    brackets.push(json!([
                        at,
                        dir,
                        span(found.start),
                        found.end.map(span),
                        found.matched
                    ]));
                }
            }
        }
        assert_eq!(json!(brackets), row["brackets"], "{name} brackets");
        let at_caret = |at| {
            state
                .prepare_transaction(&[TransactionSpec {
                    selection: Some(&EditorSelection::single(at, at)),
                    ..Default::default()
                }])
                .unwrap()
                .apply()
                .unwrap()
                .state
        };
        for query in row["selection"].as_array().unwrap() {
            let at = query[0].as_u64().unwrap() as usize;
            let current = at_caret(at);
            let snapshot = |plan: Option<TransactionPlan>| {
                plan.map(|plan| {
                    assert!(plan.changes.is_empty());
                    let range = plan.selection.unwrap();
                    [range.main().anchor(), range.main().head()]
                })
            };
            let actual = [
                select_markdown_parent_syntax_utf16(&current).unwrap(),
                cursor_lr_syntax_utf16(&current, Assoc::Before).unwrap(),
                cursor_lr_syntax_utf16(&current, Assoc::After).unwrap(),
            ]
            .map(snapshot);
            assert_eq!(
                json!(actual).as_array().unwrap().as_slice(),
                &query.as_array().unwrap()[1..],
                "{name} selection {at}"
            );
        }
        let applied = |state: &EditorState, plan: Option<TransactionPlan>| {
            plan.map(|plan| {
                let next = plan.apply(state).unwrap().state;
                json!({"lines": next.text().to_lines(), "head": next.selection().main().head()})
            })
        };
        for query in row["newlines"].as_array().unwrap() {
            let at = query[0].as_u64().unwrap() as usize;
            let current = at_caret(at);
            let result = applied(&current, insert_newline_and_indent(&current).unwrap());
            assert_eq!(json!(result), query[1], "{name} newline at {at}");
        }
        for query in row["quotes"].as_array().unwrap() {
            let at = query[0].as_u64().unwrap() as usize;
            let current = at_caret(at);
            let quote: Vec<u16> = serde_json::from_value(query[1].clone()).unwrap();
            let result = applied(&current, insert_bracket(&current, &quote).unwrap());
            assert_eq!(json!(result), query[2], "{name} quote at {at}");
        }
        for query in row["completion"].as_array().unwrap() {
            let at = query["at"].as_u64().unwrap() as usize;
            let sources = completion_sources_at(&state, at).unwrap();
            let expected = query["results"].as_array().unwrap();
            assert_eq!(
                sources.len(),
                expected.len(),
                "{name} completion sources at {at}"
            );
            for (number, (source, expect)) in sources.iter().zip(expected).enumerate() {
                let value = source(&state, at, true).unwrap().map(|result| {
                    json!({"from": result.from, "to": result.to, "options": result.options.iter()
                        .map(|option| json!([option.label, option.kind.as_ref().map(|kind| String::from_utf16(kind).unwrap())]))
                        .collect::<Vec<_>>()})
                });
                assert_eq!(&json!(value), expect, "{name} completion {number} at {at}");
            }
        }
    }
}
