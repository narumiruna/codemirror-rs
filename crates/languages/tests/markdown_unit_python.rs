use std::{ops::Range, sync::Arc};

use codemirror_autocomplete::autocomplete::utf16::CompletionSource;
use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::language::{
    HighlightTag, TagModifier,
    lezer::{LANGUAGE_DATA, LanguageFacet, SyntaxNode, style_tags, unit_highlight_snapshot},
    markdown::{
        MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser::Python, MarkdownUnitSyntax,
        markdown_syntax_utf16, markdown_utf16_extension, markdown_utf16_with_code_languages,
    },
    python::{PythonLanguage, python_language, python_syntax_utf16},
    utf16::{
        BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
    },
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/markdown_unit_python.jsonl")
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
fn oracle_uses_the_selected_sha512_pins() {
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let header = rows().next().unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in [
        "@codemirror/lang-python",
        "@lezer/python",
        "@lezer/lr",
        "@codemirror/lang-markdown",
        "@lezer/markdown",
    ] {
        assert!(packages.iter().any(|package| package[0] == name));
    }
    for package in packages {
        let pin = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|table| manifest[table].as_array().unwrap())
            .find(|pin| pin["name"] == package[0])
            .unwrap();
        assert_eq!(
            [&package[1], &package[2]],
            [&pin["version"], &pin["integrity"]]
        );
    }
}

struct Parsers {
    named: PythonLanguage,
    facet: LanguageFacet,
}

impl Parsers {
    fn new() -> Self {
        let facet = LanguageFacet::new(Some(LanguageData::default().with("probe", "named")));
        let root = facet.clone();
        let named = python_language()
            .configure(Some(true), None)
            .with_node_props(&[
                LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(root.clone()))),
                style_tags([("Comment", vec![HighlightTag::new("labelName")])]).unwrap(),
            ]);
        Self { named, facet }
    }

    fn extension(named: PythonLanguage, host: MarkdownConfig) -> Extension {
        markdown_utf16_with_code_languages(
            host,
            MarkdownUnitCodeConfig {
                code_languages: Arc::new([("py".encode_utf16().collect(), Python(named))]),
                default_code_language: Some(Python(python_language().clone())),
            },
        )
    }

    fn editor(row: &Value, extension: Extension) -> EditorState {
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            Extension::group([
                extension,
                python_language().utf16_data(LanguageData::default().with("probe", "stock")),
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
        assert!(python_syntax_utf16(state).unwrap().is_none());
        let syntax = syntax(state);
        let paint = unit_highlight_snapshot(state).unwrap().unwrap();
        assert_eq!(syntax.root().range(), 0..len);
        let overlays: Vec<_> = syntax
            .code_overlays()
            .iter()
            .map(|code| {
                let ranges = code.included_ranges();
                let root = code.root_in_source();
                assert_eq!(root.range(), ranges[0].start..ranges.last().unwrap().end);
                let facet = root.node_type().unwrap().data_facet().unwrap();
                assert!(facet == &self.facet || facet == python_language().data_facet());
                let context = code.tree().highlight_context();
                for range in ranges {
                    assert_eq!(paint.highlight_context(range.clone()), context);
                }
                for pair in ranges.windows(2).filter(|pair| pair[0].end < pair[1].start) {
                    assert_ne!(paint.highlight_context(pair[0].end..pair[1].start), context);
                }
                json!({"kind": code.host_kind().name(), "host": bounds(code.host_range()),
                "ranges": ranges.iter().cloned().map(bounds).collect::<Vec<_>>(),
                "nodes": nodes(root), "named": facet == &self.facet})
            })
            .collect();
        assert_eq!(json!(overlays), row["overlays"], "{label} trees");

        let stock = python_language();
        let regions: Vec<_> = stock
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
                assert_eq!(
                    data.as_slice(),
                    match want {
                        'N' => &["named"][..],
                        'S' => &["stock"][..],
                        _ => &[],
                    },
                    "{label} data {at} {side:?}"
                );
                let comments = state
                    .language_data_at::<CommentTokens>("commentTokens", at, side)
                    .unwrap();
                assert_eq!(
                    comments.first().and_then(|tokens| tokens.line.as_deref()) == Some(&[35]),
                    want == 'S'
                );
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
        assert_eq!(json!(highlights), row["highlights"], "{label} highlights");
        let folds: Vec<_> = (1..=text.line_count())
            .map(|i| foldable(state, text.line(i).unwrap().range).map(bounds))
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
                "{label} brackets"
            );
            for (at, want) in
                serde_json::from_value::<Vec<(usize, Option<usize>)>>(probe["indent"].clone())
                    .unwrap()
            {
                assert_eq!(
                    get_indentation(&cx, at).unwrap(),
                    want,
                    "{label} indentation at {at}"
                );
            }
        }
    }
}

fn syntax(state: &EditorState) -> Arc<MarkdownUnitSyntax> {
    markdown_syntax_utf16(state).unwrap().unwrap()
}

#[test]
fn python_mounts_replay_shared_services_and_keep_old_snapshots() {
    let parsers = Parsers::new();
    let extension = || Parsers::extension(parsers.named.clone(), MarkdownConfig::default());
    let mut rows = rows().filter(|row| row.get("lines").is_some());
    let mut prior = rows.next().unwrap();
    let mut state = Parsers::editor(&prior, extension());
    parsers.check(&state, &prior);
    assert!(
        syntax(&Parsers::editor(&prior, markdown_utf16_extension()))
            .code_overlays()
            .is_empty()
    );
    for row in rows {
        let Some(edit) = row.get("edit") else {
            parsers.check(&Parsers::editor(&row, extension()), &row);
            continue;
        };
        let (from, to, insert): (usize, usize, Vec<u16>) =
            serde_json::from_value(edit.clone()).unwrap();
        let edit = Change::new(from..to, Text::from_units(&insert).unwrap());
        let changes = ChangeSet::of(state.text().len(), [edit]).unwrap();
        let prepared = state
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                ..Default::default()
            }])
            .unwrap();
        let proposed = syntax(prepared.state().unwrap());
        let next = prepared.apply().unwrap().state;
        assert!(Arc::ptr_eq(&proposed, &syntax(&next)));
        parsers.check(&next, &row);
        parsers.check(&state, &prior);
        (state, prior) = (next, row);
    }
}

#[test]
fn python_strict_selection_omits_not_falls_back_and_handle_identity_controls_rebuilds() {
    let row = rows().find(|row| row["omitted"] == true).unwrap();
    let parsers = Parsers::new();
    let slot = Compartment::new();
    let host = MarkdownConfig::default();
    let state = Parsers::editor(
        &row,
        slot.of(Parsers::extension(parsers.named.clone(), host)),
    );
    let before = syntax(&state);
    assert_eq!(before.code_overlays().len(), 1);
    let switch = |named, host| {
        state
            .prepare_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(Parsers::extension(named, host))],
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state
    };
    let same = switch(
        parsers.named.clone(),
        MarkdownConfig {
            add_keymap: false,
            ..host
        },
    );
    assert!(Arc::ptr_eq(&before, &syntax(&same)));
    let next = switch(parsers.named.configure(Some(false), None), host);
    let after = syntax(&next);
    assert_eq!(after.code_overlays().len(), 2);
    assert!(!Arc::ptr_eq(&before, &after));
    assert!(
        nodes(after.code_overlays()[0].root_in_source())
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node[1] == 0)
    );
    assert!(Arc::ptr_eq(&before, &syntax(&state)));
}
