use std::{ops::Range, sync::Arc, time::Duration};

use codemirror_autocomplete::autocomplete::utf16::{
    CompletionSourceConfig, CompletionSourceSession, completion_sources_at, picked_completion,
};
use codemirror_languages::language::{
    css::{
        css_language,
        utf16::{css_completion_source, css_completion_support},
    },
    html::{
        HtmlOptions, HtmlUnitMount, html_language, html_syntax_utf16, parse_raw_utf16,
        parse_raw_utf16_ranges,
        utf16::{html_completion_source, html_completion_support},
    },
    javascript::{
        JavascriptOptions, javascript_language,
        utf16::{local_completion_source, local_completion_support},
    },
    lezer::{ParseError, SyntaxNode},
    php::{php_language, php_syntax_utf16},
};
use codemirror_state::{
    LanguageData,
    utf16::{EditorSelection, EditorState, Extension, StateConfig, Text, TextInput},
};
use serde_json::{Value, json};

fn at(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = lines
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            let mut units = Vec::new();
            for piece in line.as_array().unwrap() {
                if piece.is_number() {
                    units.resize(units.len() + at(piece), u16::from(b' '));
                } else {
                    units.extend(serde_json::from_value::<Vec<u16>>(piece.clone()).unwrap());
                }
            }
            units
        })
        .collect();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn ranges(value: &Value) -> Vec<Range<usize>> {
    serde_json::from_value::<Vec<[usize; 2]>>(value.clone())
        .unwrap()
        .into_iter()
        .map(|[from, to]| from..to)
        .collect()
}

fn nodes(root: SyntaxNode<'_>) -> Value {
    let mut pending = vec![(0, root)];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end,
            node.is_error()
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn check(state: &EditorState, snapshot: &Value, sparse: bool, name: &str) {
    let doc = state.text();
    assert_eq!(*doc, text(&snapshot["lines"]), "{name}: exact text");
    let included = ranges(&snapshot["ranges"]);
    let units = doc.to_units();
    let parsed = [true, false].map(|strict| {
        let options = HtmlOptions::default();
        let parsed = if sparse {
            parse_raw_utf16_ranges(&units, &included, options, strict)
        } else {
            parse_raw_utf16(&units, options, strict)
        };
        match parsed {
            Ok(tree) => json!({"nodes": nodes(tree.root_at(included[0].start).unwrap())}),
            Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
            Err(error) => panic!("{name}: unexpected parse failure: {error}"),
        }
    });
    assert_eq!(json!(parsed), snapshot["syntax"], "{name}: raw parses");
    let check_mounts = |root, mounts: &[HtmlUnitMount]| {
        assert_eq!(nodes(root), parsed[1]["nodes"], "{name}: published host");
        let expected = snapshot["mounts"].as_array().unwrap();
        assert_eq!(mounts.len(), expected.len(), "{name}");
        for (mount, row) in mounts.iter().zip(expected) {
            let range = at(&row[0][0])..at(&row[0][1]);
            assert_eq!(mount.range(), range, "{name}");
            assert_eq!(mount.included_ranges(), ranges(&row[1]), "{name}");
            assert_eq!(*mount.text(), doc.slice(range).unwrap(), "{name}");
            assert_eq!(nodes(mount.tree().root()), row[2], "{name}: child tree");
        }
    };
    if sparse {
        let php = php_syntax_utf16(state).unwrap().unwrap();
        let html = php.html().unwrap();
        assert_eq!(html.ranges(), included, "{name}: HTML overlay");
        check_mounts(html.root(), html.mounts());
    } else {
        let html = html_syntax_utf16(state).unwrap().unwrap();
        check_mounts(html.tree().root(), html.mounts());
    }
    for query in snapshot["probes"].as_array().unwrap() {
        let position = at(&query[0]);
        let actual: String = [-1., 0., 1.]
            .into_iter()
            .map(|side| {
                let probe = state
                    .language_data_at_with_side::<char>("probe", position, side)
                    .unwrap();
                assert_eq!(probe.len(), 1);
                probe[0]
            })
            .collect();
        assert_eq!(
            actual,
            query[1].as_str().unwrap(),
            "{name}: sides at {position}"
        );
    }
}

#[test]
fn mounted_body_opener_routes_match_pinned_snapshots_and_accepted_completions() {
    let html = html_language().with_stock_mounts();
    let php = php_language().with_html_base(&html);
    let javascript = javascript_language(JavascriptOptions::default());
    let css = css_language();
    let probe = |ch| LanguageData::default().with("probe", ch);
    for row in include_str!("fixtures/html_body_opener_routing.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let sparse = row["sparse"].as_bool().unwrap();
        let before = &row["before"];
        let pick = &row["pick"];
        let doc = text(&before["lines"]);
        let position = pick["pos"].as_u64().unwrap_or(0).try_into().unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(position, position),
            Extension::group([
                if sparse {
                    php.utf16_extension()
                } else {
                    html.utf16_extension()
                },
                StateConfig::default().with_line_separator(&[13, 10]).into(),
                html.utf16_data(probe('H')),
                php.utf16_data(probe('P')),
                css.utf16_data(probe('C')),
                javascript.utf16_data(probe('J')),
                html_completion_support(html_completion_source().clone()),
                css_completion_support(),
                local_completion_support(),
            ]),
        )
        .unwrap();
        check(&state, before, sparse, name);
        if pick.is_null() {
            continue;
        }
        let source = match pick["source"].as_str().unwrap() {
            "css" => css_completion_source(),
            "js" => local_completion_source(),
            _ => unreachable!(),
        };
        let sources = completion_sources_at(&state, position).unwrap();
        assert_eq!(sources.len(), 1, "{name}");
        assert!(Arc::ptr_eq(&sources[0], source), "{name}");
        let result = source(&state, position, true).unwrap().unwrap();
        assert_eq!(json!([result.from, result.to]), pick["endpoints"], "{name}");
        let mut session =
            CompletionSourceSession::new(&state, CompletionSourceConfig::default(), |a, b| {
                a.label.cmp(b.label)
            })
            .unwrap();
        assert!(session.start_completion(Duration::ZERO));
        assert!(session.poll(session.deadline().unwrap()).unwrap());
        let ready = session.ready().expect("open completion list");
        let label: Vec<u16> = serde_json::from_value(pick["label"].clone()).unwrap();
        let chosen = ready
            .rows()
            .iter()
            .find(|row| row.item.label.as_ref() == label)
            .unwrap_or_else(|| panic!("{name}: missing completion"));
        let accepted = ready
            .accept(&state, chosen)
            .unwrap()
            .unwrap()
            .apply()
            .unwrap();
        assert_eq!(
            accepted.annotation(picked_completion()),
            Some(chosen.item.as_ref())
        );
        assert!(accepted.is_user_event("input.complete") && accepted.scroll_into_view);
        assert_eq!(
            accepted.state.selection().main().head(),
            at(&pick["caret"]),
            "{name}"
        );
        check(&accepted.state, &pick["after"], sparse, name);
        check(&state, before, sparse, name);
    }
}
