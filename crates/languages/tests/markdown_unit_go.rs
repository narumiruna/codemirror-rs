use std::{ops::Range, sync::Arc};

use codemirror_autocomplete::autocomplete::utf16::CompletionSource;
use codemirror_commands::utf16::CommentTokens;
use codemirror_language::utf16::{
    BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
};
use codemirror_languages::{
    language::{
        HighlightTag, TagModifier,
        go::go_syntax_utf16,
        lezer::{
            LANGUAGE_DATA, LanguageFacet, ParseError, SyntaxNode, style_tags,
            unit_highlight_snapshot,
        },
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser::Go,
            markdown_syntax_utf16, markdown_utf16_with_code_languages,
        },
    },
    language_data::{GoLanguage, go_language},
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/markdown_unit_go.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn bounds(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn nodes(root: SyntaxNode<'_>) -> Value {
    let mut stack = vec![(0, root)];
    let mut rows = Vec::new();
    while let Some((depth, node)) = stack.pop() {
        let [from, to] = bounds(node.range());
        rows.push(json!([depth, node.term(), node.name(), from, to]));
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

#[test]
fn ranged_go_matches_verified_upstream_in_original_units() {
    let mut rows = rows();
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in [
        "@codemirror/lang-go",
        "@codemirror/lang-markdown",
        "@lezer/go",
        "@lezer/lr",
        "@lezer/markdown",
    ] {
        assert!(packages.iter().any(|package| package["name"] == name));
    }
    for package in packages {
        let pin = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|table| manifest[table].as_array().unwrap())
            .find(|pin| pin["name"] == package["name"])
            .unwrap();
        for key in ["version", "integrity", "commit"] {
            assert_eq!(package[key], pin[key]);
        }
    }
    let stock = go_language();
    let strict = stock.configure(Some(true), None);
    for row in rows.filter(|row| row.get("raw").is_some()) {
        let case = &row["raw"];
        let units: Vec<u16> = serde_json::from_value(case["units"].clone()).unwrap();
        let ranges: Vec<(usize, usize)> = serde_json::from_value(case["ranges"].clone()).unwrap();
        let ranges: Vec<_> = ranges.into_iter().map(|(from, to)| from..to).collect();
        let origin = ranges[0].start;
        for (mode, parser) in [("strict", &strict), ("permissive", stock)] {
            let actual = match parser.parse_utf16_ranges(&units, &ranges) {
                Ok(tree) => {
                    assert_eq!(tree.root().range(), 0..ranges.last().unwrap().end - origin);
                    nodes(tree.root_at(origin).unwrap())
                }
                Err(ParseError::UnexpectedToken { offset, .. }) => json!({"error": offset}),
                Err(error) => panic!("{}: {error:?}", row["name"]),
            };
            assert_eq!(actual, case[mode], "{} {mode}", row["name"]);
        }
    }
    for (ranges, offset, end) in [
        (vec![1..3, 2..4], 2, 4),
        (vec![1..2, 3..3, 5..6], 3, 3),
        (vec![1..2, 4..10], 4, 10),
    ] {
        assert!(matches!(strict.parse_utf16_ranges(&[0; 6], &ranges),
            Err(ParseError::InvalidInputRange { offset: from, end: to }) if (from, to) == (offset, end)));
    }
}

struct Parsers {
    named: GoLanguage,
    facet: LanguageFacet,
}

impl Parsers {
    fn new() -> Self {
        let facet = LanguageFacet::new(Some(LanguageData::default().with("probe", "named")));
        let root_facet = facet.clone();
        let named = go_language().with_node_props(&[
            LANGUAGE_DATA
                .add(move |row| (row.name() == "SourceFile").then(|| Some(root_facet.clone()))),
            style_tags([("BlockComment", vec![HighlightTag::new("labelName")])]).unwrap(),
        ]);
        Self { named, facet }
    }

    fn editor(&self, row: &Value, strict: bool) -> EditorState {
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let named = Go(self.named.configure(Some(strict), None));
        let config = MarkdownUnitCodeConfig {
            code_languages: Arc::new([("go".encode_utf16().collect(), named)]),
            default_code_language: Some(Go(go_language().clone())),
        };
        EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                markdown_utf16_with_code_languages(MarkdownConfig::default(), config),
                go_language().utf16_data(LanguageData::default().with("probe", "stock")),
                StateConfig::default()
                    .with_line_separator(&[126, 126])
                    .into(),
            ]),
        )
        .unwrap()
    }

    fn check(&self, state: &EditorState, row: &Value) {
        let label = &row["name"];
        let text = state.text();
        let len = text.len();
        assert_eq!(json!(text.to_lines()), row["lines"], "{label} stored units");
        assert!(go_syntax_utf16(state).unwrap().is_none());
        let syntax = markdown_syntax_utf16(state).unwrap().unwrap();
        assert_eq!(syntax.root().range(), 0..len);
        let paint = unit_highlight_snapshot(state).unwrap().unwrap();
        let overlays: Vec<_> = syntax
            .code_overlays()
            .iter()
            .map(|code| {
                let ranges = code.included_ranges();
                let root = code.root_in_source();
                assert_eq!(root.range(), ranges[0].start..ranges.last().unwrap().end);
                let facet = root.node_type().unwrap().data_facet().unwrap();
                assert!(facet == &self.facet || facet == go_language().data_facet());
                let context = code.tree().highlight_context();
                for range in ranges {
                    assert_eq!(paint.highlight_context(range.clone()), context);
                }
                for pair in ranges.windows(2).filter(|p| p[0].end < p[1].start) {
                    assert_ne!(paint.highlight_context(pair[0].end..pair[1].start), context);
                }
                json!({"kind": code.host_kind().name(), "host": bounds(code.host_range()),
                "ranges": ranges.iter().cloned().map(bounds).collect::<Vec<_>>(),
                "nodes": nodes(root), "named": facet == &self.facet})
            })
            .collect();
        assert_eq!(json!(overlays), row["overlays"], "{label} trees");
        let regions: Vec<_> = go_language()
            .find_regions_utf16(state)
            .unwrap()
            .into_iter()
            .map(bounds)
            .collect();
        assert_eq!(json!(regions), row["regions"], "{label} regions");
        let mut active = row["active"].as_str().unwrap().chars();
        for at in 0..=len {
            for side in [Assoc::Before, Assoc::After] {
                let want = active.next().unwrap();
                let data = state.language_data_at::<&str>("probe", at, side).unwrap();
                let comments = state
                    .language_data_at::<CommentTokens>("commentTokens", at, side)
                    .unwrap();
                assert_eq!(
                    data.as_slice(),
                    match want {
                        'N' => &["named"][..],
                        'S' => &["stock"][..],
                        _ => &[],
                    },
                    "{label} data {at} {side:?}"
                );
                assert_eq!(
                    comments.first().and_then(|tokens| tokens.line.as_deref()) == Some(&[47, 47]),
                    want == 'S'
                );
                assert_eq!(
                    go_language().is_active_at_utf16(state, at, side).unwrap(),
                    want == 'S'
                );
                if want != '-' {
                    assert!(
                        state
                            .language_data_at::<CompletionSource>("autocomplete", at, side)
                            .unwrap()
                            .is_empty(),
                        "{label} mounted completion {at} {side:?}"
                    );
                }
            }
        }
        assert!(active.next().is_none());
        let mut highlights: Vec<(usize, usize, String)> = Vec::new();
        for span in paint.highlights(0..len).unwrap() {
            let style = span
                .tags
                .iter()
                .map(|tag| {
                    let suffix = match tag.modifiers() {
                        [] => "",
                        [TagModifier::Definition] => ".definition",
                        [TagModifier::Definition, TagModifier::Function] => ".definition.function",
                        other => panic!("unexpected modifiers: {other:?}"),
                    };
                    format!("{}{suffix}", tag.name())
                })
                .collect::<Vec<_>>()
                .join(" ");
            if let Some(last) = highlights
                .last_mut()
                .filter(|last| last.1 == span.range.start && last.2 == style)
            {
                last.1 = span.range.end;
            } else {
                highlights.push((span.range.start, span.range.end, style));
            }
        }
        assert_eq!(json!(highlights), row["highlights"], "{label} highlights");
        let folds: Vec<_> = (1..=text.line_count())
            .map(|line| foldable(state, text.line(line).unwrap().range).map(bounds))
            .collect();
        assert_eq!(json!(folds), row["folds"], "{label} folds");
        let cx = IndentContext::new(state, IndentOptions::default()).unwrap();
        for probe in row["probes"].as_array().unwrap() {
            let at = serde_json::from_value(probe["at"].clone()).unwrap();
            let hit = match_brackets(state, at, Assoc::After, BracketConfig::default())
                .unwrap()
                .unwrap();
            assert_eq!(
                json!([bounds(hit.start), hit.end.map(bounds), hit.matched]),
                probe["bracket"],
                "{label} bracket {at}"
            );
            let at = serde_json::from_value(probe["indentAt"].clone()).unwrap();
            assert_eq!(
                json!(get_indentation(&cx, at).unwrap()),
                probe["indent"],
                "{label} indentation {at}"
            );
        }
    }
}

#[test]
fn go_code_mounts_match_pinned_services_and_retain_editor_snapshots() {
    let mut rows = rows().filter(|row| row.get("lines").is_some());
    let parsers = Parsers::new();
    let mut prior = rows.next().unwrap();
    let mut state = parsers.editor(&prior, true);
    parsers.check(&state, &prior);
    for row in rows {
        let Some(edit) = row.get("edit") else {
            let strict = row["name"] != "permissive recovery";
            parsers.check(&parsers.editor(&row, strict), &row);
            continue;
        };
        let (from, to, insert): (usize, usize, Vec<u16>) =
            serde_json::from_value(edit.clone()).unwrap();
        let change = Change::new(from..to, Text::from_units(&insert).unwrap());
        let changes = ChangeSet::of(state.text().len(), [change]).unwrap();
        let prepared = state
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                ..Default::default()
            }])
            .unwrap();
        if let Some(at) = row.get("errorAt") {
            assert!(
                matches!(prepared.state(), Err(codemirror_state::EditError::Configuration(codemirror_state::ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset, .. }))) if json!(offset) == *at)
            );
            parsers.check(&state, &row);
            continue;
        }
        let proposed = markdown_syntax_utf16(prepared.state().unwrap())
            .unwrap()
            .unwrap();
        let next = prepared.apply().unwrap().state;
        assert!(Arc::ptr_eq(
            &proposed,
            &markdown_syntax_utf16(&next).unwrap().unwrap()
        ));
        parsers.check(&next, &row);
        parsers.check(&state, &prior);
        (state, prior) = (next, row);
    }
}
