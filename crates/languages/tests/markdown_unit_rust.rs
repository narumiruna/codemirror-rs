use std::{ops::Range, sync::Arc};

use codemirror_autocomplete::autocomplete::{
    brackets::utf16::CloseBracketData, utf16::CompletionSource,
};
use codemirror_commands::utf16::CommentTokens;
use codemirror_language::utf16::{
    BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
};
use codemirror_languages::language::lezer::NodeProp;
use codemirror_languages::{
    language::{
        HighlightTag, TagModifier,
        lezer::{
            LANGUAGE_DATA, LanguageFacet, ParseError, SyntaxNode, style_tags,
            unit_highlight_snapshot,
        },
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser::Rust,
            markdown_syntax_utf16, markdown_utf16_with_code_languages,
        },
        rust::rust_syntax_utf16,
    },
    language_data::rust_language,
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
    include_str!("fixtures/markdown_unit_rust.jsonl")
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
fn ranged_rust_matches_verified_upstream_in_original_units() {
    let mut rows = rows();
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in [
        "@codemirror/lang-rust",
        "@codemirror/lang-markdown",
        "@lezer/rust",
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
    let stock = rust_language();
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
                    assert!(
                        tree.root().node_type().unwrap().data_facet() == Some(stock.data_facet())
                    );
                    nodes(tree.root_at(origin).unwrap())
                }
                Err(ParseError::UnexpectedToken { offset, .. }) => json!({"error": offset}),
                Err(error) => panic!("{} {mode}: {error:?}", row["name"]),
            };
            assert_eq!(actual, case[mode], "{} {mode}", row["name"]);
        }
        if let Some(stages) = case["stages"].as_array() {
            let marker = NodeProp::new();
            let configured = stock.with_node_props(&[marker.add(|n| n.is_top().then_some(42))]);
            let mut job = configured
                .parse_job_utf16_ranges(units.clone(), &ranges)
                .unwrap();
            assert_eq!(job.origin(), origin);
            let len = ranges.last().unwrap().end - origin;
            for stage in stages {
                let upto = serde_json::from_value(stage[0].clone()).unwrap();
                let output = (0..1024)
                    .find_map(|_| {
                        let step = job.advance(upto, 1).unwrap();
                        assert!(step.rounds <= 1);
                        step.output
                    })
                    .expect("ranged live frontier reached the cutoff");
                assert_eq!((output.parsed_to, output.complete), (upto, upto == len));
                assert_eq!(output.tree.root().prop(&marker), Some(&42));
                assert_eq!(
                    nodes(output.tree.root_at(origin).unwrap()),
                    stage[1],
                    "{} cutoff {upto}",
                    row["name"]
                );
                assert!(!job.rebind_unread_tail(units.clone(), upto));
            }
            let mut job = strict
                .parse_job_utf16_ranges(units.clone(), &ranges)
                .unwrap();
            let expected: usize = serde_json::from_value(case["strict"]["error"].clone()).unwrap();
            assert!(
                matches!(job.advance(len, 1024), Err(ParseError::UnexpectedToken {offset, ..}) if offset == expected)
            );
        }
    }
    for (ranges, offset, end) in [
        (vec![1..3, 2..4], 2, 4),
        (vec![1..2, 3..3, 5..6], 3, 3),
        (vec![1..2, 4..10], 4, 10),
    ] {
        assert!(matches!(strict.parse_job_utf16_ranges(vec![0; 6], &ranges),
            Err(ParseError::InvalidInputRange { offset: from, end: to }) if (from, to) == (offset, end)));
        assert!(matches!(strict.parse_utf16_ranges(&[0; 6], &ranges),
            Err(ParseError::InvalidInputRange { offset: from, end: to }) if (from, to) == (offset, end)));
    }
}

fn check_mounts(state: &EditorState, row: &Value, facet: &LanguageFacet) {
    let text = state.text();
    let len = text.len();
    let stock = rust_language();
    assert_eq!(json!(text.to_lines()), row["lines"]);
    assert!(rust_syntax_utf16(state).unwrap().is_none());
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
            let root_facet = root.node_type().unwrap().data_facet().unwrap();
            assert!(root_facet == facet || root_facet == stock.data_facet());
            let context = code.tree().highlight_context();
            for range in ranges {
                assert_eq!(paint.highlight_context(range.clone()), context);
            }
            for pair in ranges.windows(2).filter(|pair| pair[0].end < pair[1].start) {
                assert_ne!(paint.highlight_context(pair[0].end..pair[1].start), context);
            }
            json!({"kind": code.host_kind().name(), "host": bounds(code.host_range()),
                "ranges": ranges.iter().cloned().map(bounds).collect::<Vec<_>>(),
                "nodes": nodes(root), "named": root_facet == facet})
        })
        .collect();
    assert_eq!(json!(overlays), row["overlays"], "{} trees", row["name"]);
    let regions: Vec<_> = stock
        .find_regions_utf16(state)
        .unwrap()
        .into_iter()
        .map(bounds)
        .collect();
    assert_eq!(json!(regions), row["regions"]);
    let mut active = row["active"].as_str().unwrap().chars();
    for at in 0..=len {
        for side in [Assoc::Before, Assoc::After] {
            let want = active.next().unwrap();
            let data = state.language_data_at::<&str>("probe", at, side).unwrap();
            let comments = state
                .language_data_at::<CommentTokens>("commentTokens", at, side)
                .unwrap();
            let brackets = state
                .language_data_at::<CloseBracketData>("closeBrackets", at, side)
                .unwrap();
            assert_eq!(
                data.as_slice(),
                match want {
                    'N' => &["named"][..],
                    'S' => &["stock"][..],
                    _ => &[],
                },
                "data at {at} {side:?}"
            );
            assert_eq!(
                comments.first().and_then(|tokens| tokens.line.as_deref()),
                (want == 'S').then_some(&[47, 47][..])
            );
            if want == 'S' {
                assert_eq!(
                    brackets[0].string_prefixes,
                    [vec![98], vec![114], vec![98, 114]]
                );
            } else {
                assert!(brackets.is_empty());
            }
            assert_eq!(
                stock.is_active_at_utf16(state, at, side).unwrap(),
                want == 'S'
            );
            if want != '-' {
                assert!(
                    state
                        .language_data_at::<CompletionSource>("autocomplete", at, side)
                        .unwrap()
                        .is_empty()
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
                    [TagModifier::Special] => ".special",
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
    assert_eq!(
        json!(highlights),
        row["highlights"],
        "{} highlights",
        row["name"]
    );
    let folds: Vec<_> = (1..=text.line_count())
        .map(|line| foldable(state, text.line(line).unwrap().range).map(bounds))
        .collect();
    assert_eq!(json!(folds), row["folds"]);
    let cx = IndentContext::new(state, IndentOptions::default()).unwrap();
    for probe in row["probes"].as_array().unwrap() {
        let at = serde_json::from_value(probe["at"].clone()).unwrap();
        let hit = match_brackets(state, at, Assoc::After, BracketConfig::default())
            .unwrap()
            .unwrap();
        assert_eq!(
            json!([bounds(hit.start), hit.end.map(bounds), hit.matched]),
            probe["bracket"]
        );
        let at = serde_json::from_value(probe["indentAt"].clone()).unwrap();
        assert_eq!(json!(get_indentation(&cx, at).unwrap()), probe["indent"]);
    }
}

#[test]
fn rust_mounts_match_editor_services_and_reject_a_strict_edit() {
    let mut rows = rows().filter(|row| row.get("lines").is_some() || row.get("edit").is_some());
    let before = rows.next().unwrap();
    let broken = rows.next().unwrap();
    assert!(rows.next().is_none());
    let lines: Vec<Vec<u16>> = serde_json::from_value(before["lines"].clone()).unwrap();
    let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let facet = LanguageFacet::new(Some(LanguageData::default().with("probe", "named")));
    let root_facet = facet.clone();
    let stock = rust_language();
    let named = stock
        .with_node_props(&[
            LANGUAGE_DATA
                .add(move |row| (row.name() == "SourceFile").then(|| Some(root_facet.clone()))),
            style_tags([("BlockComment", vec![HighlightTag::new("labelName")])]).unwrap(),
        ])
        .configure(Some(true), None);
    let config = MarkdownUnitCodeConfig {
        code_languages: Arc::new([("rust".encode_utf16().collect(), Rust(named))]),
        default_code_language: Some(Rust(stock.clone())),
    };
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        Extension::group([
            markdown_utf16_with_code_languages(MarkdownConfig::default(), config),
            stock.utf16_data(LanguageData::default().with("probe", "stock")),
            StateConfig::default()
                .with_line_separator(&[126, 126])
                .into(),
        ]),
    )
    .unwrap();
    check_mounts(&state, &before, &facet);
    let (from, to, insert): (usize, usize, Vec<u16>) =
        serde_json::from_value(broken["edit"].clone()).unwrap();
    let changes = ChangeSet::of(
        state.text().len(),
        [Change::new(from..to, Text::from_units(&insert).unwrap())],
    )
    .unwrap();
    let tx = state
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&changes)),
            ..Default::default()
        }])
        .unwrap();
    assert!(
        matches!(tx.state(), Err(codemirror_state::EditError::Configuration(
        codemirror_state::ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset, .. })
    )) if Some(offset as u64) == broken["error"].as_u64())
    );
    check_mounts(&state, &before, &facet);
}
