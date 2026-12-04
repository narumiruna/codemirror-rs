use std::{ops::Range, sync::Arc};

use codemirror_commands::utf16::CommentTokens;
use codemirror_language::utf16::{
    BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
};
use codemirror_languages::{
    language::{
        HighlightTag,
        java::{JavaTop, java_syntax_utf16, parse_raw_utf16_ranges},
        lezer::{
            LANGUAGE_DATA, LanguageFacet, ParseError, SyntaxNode, SyntaxTree, style_tags,
            unit_highlight_snapshot,
        },
        markdown::{
            MarkdownConfig, MarkdownUnitCode, MarkdownUnitCodeConfig, MarkdownUnitCodeParser::Java,
            markdown_syntax_utf16, markdown_utf16_with_code_languages,
        },
    },
    language_data::{JavaLanguage, java_language},
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/markdown_unit_java.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn bounds(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn ranges(value: &Value) -> Vec<Range<usize>> {
    let pairs: Vec<[usize; 2]> = serde_json::from_value(value.clone()).unwrap();
    pairs.into_iter().map(|[from, to]| from..to).collect()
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

fn outcome(result: Result<SyntaxTree, ParseError>, origin: usize) -> Value {
    match result {
        Ok(tree) => {
            assert!(!tree.has_incremental_state());
            assert_eq!(tree.root().range().start, 0);
            nodes(tree.root_at(origin).unwrap())
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"error": offset}),
        Err(error) => panic!("{error:?}"),
    }
}

#[test]
fn ranged_java_matches_pinned_raw_roots_and_absolute_strict_errors() {
    let mut rows = fixture();
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in [
        "@codemirror/lang-java",
        "@codemirror/lang-markdown",
        "@lezer/java",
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
    for row in rows.filter(|row| row.get("raw").is_some()) {
        let raw = &row["raw"];
        let top = match row["top"].as_str() {
            Some("Program") => JavaTop::Program,
            Some("ClassContent") => JavaTop::ClassContent,
            other => panic!("unexpected top: {other:?}"),
        };
        let units: Vec<u16> = serde_json::from_value(raw["units"].clone()).unwrap();
        let parts = ranges(&raw["ranges"]);
        let origin = parts[0].start;
        for (strict, mode) in [(true, "strict"), (false, "permissive")] {
            let bare = parse_raw_utf16_ranges(top, &units, &parts, strict);
            let configured = java_language().configure(Some(top), Some(strict), None);
            let configured = configured.parse_utf16_ranges(&units, &parts);
            if let (Ok(bare), Ok(configured)) = (&bare, &configured) {
                assert!(bare.configured_node_types().is_none());
                assert_eq!(
                    configured.root().range(),
                    0..parts.last().unwrap().end - origin
                );
                assert!(configured.configured_node_types().is_some());
            }
            assert_eq!(
                outcome(bare, origin),
                raw[mode],
                "{} {mode} raw",
                row["name"]
            );
            assert_eq!(
                outcome(configured, origin),
                raw[mode],
                "{} {mode} configured",
                row["name"]
            );
        }
    }
    for (parts, offset, end) in [
        (vec![1..3, 2..4], 2, 4),
        (vec![1..2, 3..3, 5..6], 3, 3),
        (vec![1..2, 4..10], 4, 10),
    ] {
        assert_eq!(
            parse_raw_utf16_ranges(JavaTop::Program, &[0; 6], &parts, true).unwrap_err(),
            ParseError::InvalidInputRange { offset, end }
        );
    }
}

struct Parsers {
    named: JavaLanguage,
    facet: LanguageFacet,
}

impl Parsers {
    fn new() -> Self {
        let facet = LanguageFacet::new(Some(LanguageData::default().with("probe", "named")));
        let custom = facet.clone();
        let named = java_language().with_node_props(&[
            LANGUAGE_DATA.add(move |row| (row.name() == "Program").then(|| Some(custom.clone()))),
            style_tags([("BlockComment", vec![HighlightTag::new("labelName")])]).unwrap(),
        ]);
        Self { named, facet }
    }

    fn editor(&self, row: &Value, strict: bool) -> EditorState {
        let doc = stored(row);
        let named = Java(self.named.configure(None, Some(strict), None));
        let members = Java(java_language().configure(Some(JavaTop::ClassContent), None, None));
        let config = MarkdownUnitCodeConfig {
            code_languages: vec![
                ("java".encode_utf16().collect(), named.clone()),
                (vec![0xd800], named),
            ]
            .into(),
            default_code_language: Some(members),
        };
        EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                markdown_utf16_with_code_languages(MarkdownConfig::default(), config),
                java_language().utf16_data(LanguageData::default().with("probe", "members")),
                StateConfig::default()
                    .with_line_separator(&[126, 126])
                    .into(),
            ]),
        )
        .unwrap()
    }

    fn overlay(&self, code: &MarkdownUnitCode) -> Value {
        let parts = code.included_ranges();
        let root = code.root_in_source();
        assert_eq!(root.range(), parts[0].start..parts.last().unwrap().end);
        let facet = root.node_type().unwrap().data_facet().unwrap();
        assert!(facet == &self.facet || facet == java_language().data_facet());
        json!({"kind": code.host_kind().name(), "host": bounds(code.host_range()),
            "ranges": parts.iter().cloned().map(bounds).collect::<Vec<_>>(),
            "nodes": nodes(root), "named": facet == &self.facet})
    }

    fn check_services(&self, state: &EditorState, row: &Value) {
        let label = &row["name"];
        let text = state.text();
        let len = text.len();
        assert_eq!(
            text.to_lines(),
            stored(row).to_lines(),
            "{label} exact lines"
        );
        assert!(java_syntax_utf16(state).unwrap().is_none());
        let syntax = markdown_syntax_utf16(state).unwrap().unwrap();
        assert_eq!(syntax.root().range(), 0..len);
        let paint = unit_highlight_snapshot(state).unwrap().unwrap();
        let mut overlays = Vec::new();
        for code in syntax.code_overlays() {
            overlays.push(self.overlay(code));
            let parts = code.included_ranges();
            let context = code.tree().highlight_context();
            for part in parts {
                assert_eq!(paint.highlight_context(part.clone()), context);
            }
            for pair in parts.windows(2).filter(|p| p[0].end < p[1].start) {
                assert_ne!(paint.highlight_context(pair[0].end..pair[1].start), context);
                assert!(
                    paint
                        .highlight_context(pair[0].end - 1..pair[1].start + 1)
                        .is_none()
                );
            }
        }
        assert_eq!(json!(overlays), row["overlays"], "{label} trees");
        let regions: Vec<_> = java_language()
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
                        'M' => &["members"][..],
                        _ => &[],
                    },
                    "{label} data: {at} {side:?}"
                );
                assert_eq!(
                    comments.first().and_then(|tokens| tokens.line.as_deref()),
                    (want == 'M').then_some(&[47, 47][..])
                );
                assert_eq!(
                    java_language().is_active_at_utf16(state, at, side).unwrap(),
                    want == 'M'
                );
            }
        }
        assert!(active.next().is_none());
        let mut spans: Vec<(usize, usize, String)> = Vec::new();
        for span in paint.highlights(0..len).unwrap() {
            let style = span
                .tags
                .iter()
                .map(|tag| {
                    let mut style = tag.name().to_owned();
                    for modifier in tag.modifiers() {
                        style.push_str(&format!(".{modifier:?}").to_ascii_lowercase());
                    }
                    style
                })
                .collect::<Vec<_>>()
                .join(" ");
            if let Some(last) = spans
                .last_mut()
                .filter(|last| last.1 == span.range.start && last.2 == style)
            {
                last.1 = span.range.end;
            } else {
                spans.push((span.range.start, span.range.end, style));
            }
        }
        assert_eq!(json!(spans), row["highlights"], "{label} highlights");
        let folds: Vec<_> = (1..=text.line_count())
            .map(|line| foldable(state, text.line(line).unwrap().range).map(bounds))
            .collect();
        assert_eq!(json!(folds), row["folds"], "{label} folds");
        let context = IndentContext::new(state, IndentOptions::default()).unwrap();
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
                json!(get_indentation(&context, at).unwrap()),
                probe["indent"],
                "{label} indent {at}"
            );
        }
    }
}

fn stored(row: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn apply_pinned_edit(state: &EditorState, row: &Value) -> EditorState {
    let (from, to, insert): (usize, usize, Vec<u16>) =
        serde_json::from_value(row["edit"].clone()).unwrap();
    let changes = ChangeSet::of(
        state.text().len(),
        [Change::new(from..to, Text::from_units(&insert).unwrap())],
    )
    .unwrap();
    let proposal = state
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&changes)),
            ..Default::default()
        }])
        .unwrap();
    let proposed = markdown_syntax_utf16(proposal.state().unwrap())
        .unwrap()
        .unwrap();
    let applied = proposal.apply().unwrap().state;
    assert!(Arc::ptr_eq(
        &proposed,
        &markdown_syntax_utf16(&applied).unwrap().unwrap()
    ));
    assert_eq!(applied.text().to_lines(), stored(row).to_lines());
    applied
}

#[test]
fn java_overlays_supply_whole_source_services_and_keep_prior_snapshots() {
    let mut rows = fixture().filter(|row| row.get("lines").is_some());
    let parsers = Parsers::new();
    let initial = rows.next().unwrap();
    let edited = rows.next().unwrap();
    let failed = rows.next().unwrap();
    let recovered = rows.next().unwrap();
    let state = parsers.editor(&initial, true);
    parsers.check_services(&state, &initial);
    let applied = apply_pinned_edit(&state, &edited);
    parsers.check_services(&applied, &edited);

    let failure = apply_pinned_edit(&applied, &failed);
    let syntax = markdown_syntax_utf16(&failure).unwrap().unwrap();
    assert_eq!(syntax.root().range(), 0..failure.text().len());
    let overlays: Vec<_> = syntax
        .code_overlays()
        .iter()
        .map(|code| parsers.overlay(code))
        .collect();
    assert_eq!(overlays, recovered["overlays"].as_array().unwrap()[1..]);
    let failed_ranges = ranges(&recovered["overlays"][0]["ranges"]);
    let error = parse_raw_utf16_ranges(
        JavaTop::Program,
        &failure.text().to_units(),
        &failed_ranges,
        true,
    );
    assert_eq!(
        outcome(error, failed_ranges[0].start),
        json!({"error": failed["edit"][0]})
    );
    parsers.check_services(&parsers.editor(&recovered, false), &recovered);
    parsers.check_services(&applied, &edited);
    parsers.check_services(&state, &initial);
}
