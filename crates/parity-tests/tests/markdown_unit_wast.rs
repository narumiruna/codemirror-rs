use std::{ops::Range, sync::Arc};

use codemirror_rs::{
    Assoc, LanguageData,
    language::{
        HighlightTag,
        lezer::{LANGUAGE_DATA, LanguageFacet, SyntaxNode, style_tags, unit_highlight_snapshot},
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser::Wast,
            markdown_syntax_utf16, markdown_utf16_with_code_languages,
        },
        utf16::foldable,
        wast::wast_syntax_utf16,
    },
    language_data::wast_language,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionChanges, TransactionSpec, commands::CommentTokens,
    },
};
use serde_json::{Value, json};

const REPLAY: &str = include_str!("fixtures/markdown_unit_wast.jsonl");

fn stored(row: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn bounds(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

struct Parsers {
    facet: LanguageFacet,
}

impl Parsers {
    fn extension(&self, strict: bool) -> Extension {
        let facet = self.facet.clone();
        let named = Wast(
            wast_language()
                .with_node_props(&[
                    LANGUAGE_DATA
                        .add(move |row| (row.name() == "Module").then(|| Some(facet.clone()))),
                    style_tags([("Type", vec![HighlightTag::new("labelName")])]).unwrap(),
                ])
                .configure(Some(strict), None),
        );
        let cfg = MarkdownUnitCodeConfig {
            code_languages: Arc::new([
                ("wast".encode_utf16().collect(), named.clone()),
                (vec![0xd800], named),
            ]),
            default_code_language: Some(Wast(wast_language().clone())),
        };
        Extension::group([
            markdown_utf16_with_code_languages(MarkdownConfig::default(), cfg),
            wast_language().utf16_data(LanguageData::default().with("probe", "stock")),
        ])
    }

    fn editor(&self, text: &Text, strict: bool) -> EditorState {
        EditorState::new_with_extensions(
            TextInput::Text(text),
            EditorSelection::single(0, 0),
            self.extension(strict),
        )
        .unwrap()
    }

    /// Match the oracle's ensureSyntaxTree(state, state.doc.length) and publication.
    fn full_editor(&self, text: &Text) -> EditorState {
        use codemirror_rs::{
            language::markdown::markdown_code_worker_utf16, view::utf16::EditorView,
        };
        let mut view = EditorView::new(self.editor(text, false));
        let worker = markdown_code_worker_utf16();
        while let Some(ticket) = worker.pending(&view).unwrap() {
            assert!(
                worker
                    .run(&mut view, &ticket, usize::MAX, ())
                    .unwrap()
                    .unwrap()
                    .published
            );
        }
        assert_eq!(
            markdown_syntax_utf16(view.state())
                .unwrap()
                .unwrap()
                .parsed_to(),
            text.len()
        );
        view.state().clone()
    }

    fn overlays(&self, state: &EditorState, summary_only: bool) -> Value {
        assert!(wast_syntax_utf16(state).unwrap().is_none());
        let syntax = markdown_syntax_utf16(state).unwrap().unwrap();
        assert_eq!(syntax.root().range(), 0..state.text().len());
        let overlays: Vec<_> = syntax.code_overlays().iter().map(|overlay| {
            let root = overlay.root_in_source();
            let facet = root.node_type().unwrap().data_facet().unwrap();
            let named = facet == &self.facet;
            assert!(named || facet == wast_language().data_facet());
            let ranges = overlay.included_ranges();
            assert_eq!(root.range(), ranges[0].start..ranges.last().unwrap().end);
            let nodes = node_rows(root);
            let nodes = if summary_only {
                let hash = serde_json::to_vec(&nodes).unwrap().into_iter().fold(0x811c9dc5u32,
                    |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x01000193));
                json!([nodes.len(), nodes.iter().filter(|row| row[1] == 0).count(), hash])
            } else {
                json!(nodes)
            };
            json!({"kind": overlay.host_kind().name(), "host": bounds(overlay.host_range()),
                "ranges": ranges.iter().cloned().map(bounds).collect::<Vec<_>>(), "nodes": nodes, "named": named})
        }).collect();
        json!(overlays)
    }

    fn check(&self, state: &EditorState, row: &Value) {
        let label = row["name"].as_str().unwrap();
        let text = state.text();
        assert_eq!(text.to_lines(), stored(row).to_lines(), "{label} text");
        assert_eq!(
            self.overlays(state, false),
            row["overlays"],
            "{label} trees"
        );
        let regions: Vec<_> = wast_language()
            .find_regions_utf16(state)
            .unwrap()
            .into_iter()
            .map(bounds)
            .collect();
        assert_eq!(json!(regions), row["regions"], "{label} regions");
        let mut active = row["active"].as_str().unwrap().chars();
        for at in 0..=text.len() {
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
                    "{label} metadata at {at} {side:?}"
                );
                assert_eq!(
                    wast_language().is_active_at_utf16(state, at, side).unwrap(),
                    want == 'S',
                    "{label} presence at {at} {side:?}"
                );
                let comments = state
                    .language_data_at::<CommentTokens>("commentTokens", at, side)
                    .unwrap();
                assert_eq!(
                    comments.first().and_then(|tokens| tokens.line.as_deref()) == Some(&[59, 59]),
                    want == 'S'
                );
                if want == 'S' {
                    assert_eq!(comments[0].block, Some((vec![40, 59], vec![59, 41])));
                }
            }
        }
        assert!(active.next().is_none());
        let snapshot = unit_highlight_snapshot(state).unwrap().unwrap();
        let mut highlights: Vec<(usize, usize, String)> = Vec::new();
        for span in snapshot.highlights(0..text.len()).unwrap() {
            let style = span
                .tags
                .iter()
                .map(|tag| {
                    assert!(tag.modifiers().is_empty());
                    tag.name()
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
            .map(|number| foldable(state, text.line(number).unwrap().range).map(bounds))
            .collect();
        assert_eq!(json!(folds), row["folds"], "{label} folds");
    }
}

fn node_rows(root: SyntaxNode<'_>) -> Vec<[usize; 4]> {
    let mut pending = vec![(root, 0)];
    let mut rows = Vec::new();
    while let Some((node, depth)) = pending.pop() {
        let [from, to] = bounds(node.range());
        rows.push([depth, node.term() as usize, from, to]);
        pending.extend(node.children().rev().map(|child| (child, depth + 1)));
    }
    rows
}

fn parsers() -> Parsers {
    Parsers {
        facet: LanguageFacet::new(Some(LanguageData::default().with("probe", "named"))),
    }
}

fn rows() -> impl Iterator<Item = Value> {
    REPLAY
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
}

#[test]
fn replays_pinned_wast_mounts_and_edit_snapshots() {
    let mut rows = rows();
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in [
        "@codemirror/lang-wast",
        "@codemirror/lang-markdown",
        "@lezer/markdown",
        "@lezer/lr",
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
    let parsers = parsers();
    let mut prior = rows.next().unwrap();
    let mut state = parsers.editor(&stored(&prior), true);
    parsers.check(&state, &prior);
    for row in rows.filter(|row| row.get("lines").is_some() || row.get("failure").is_some()) {
        if row["name"] == "permissive recovery" {
            parsers.check(&parsers.editor(&stored(&row), false), &row);
        } else {
            let (from, to, insert): (usize, usize, Vec<u16>) =
                serde_json::from_value(row["edit"].clone()).unwrap();
            let change = Change::new(from..to, Text::from_units(&insert).unwrap());
            let changes = ChangeSet::of(state.text().len(), [change]).unwrap();
            let candidate = state
                .prepare_transaction(&[TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&changes)),
                    ..Default::default()
                }])
                .unwrap();
            if let Some(failure) = row["failure"].as_u64() {
                assert!(
                    matches!(candidate.state(), Err(codemirror_rs::EditError::Configuration(
                    codemirror_rs::ConfigurationError::StrictSyntax(codemirror_rs::language::lezer::ParseError::UnexpectedToken { offset, .. })
                )) if offset as u64 == failure)
                );
                parsers.check(&state, &prior);
                continue;
            }
            let next = candidate.apply().unwrap().state;
            parsers.check(&next, &row);
            parsers.check(&state, &prior);
            state = next;
            prior = row;
        }
    }
}

#[test]
fn repeated_block_misses_fit_existing_budget_across_quote_and_list_gaps() {
    let parsers = parsers();
    let repeated = "(;".repeat(64) + " " + &")".repeat(64);
    for row in rows().filter(|row| {
        row["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("bounded"))
    }) {
        let prefix = if row["name"] == "bounded quote" {
            "> "
        } else {
            "  "
        };
        let start = if prefix == "> " { "> " } else { "- " };
        let body = format!("{prefix}{repeated}");
        let open = format!("{start}```wast");
        let close = format!("{prefix}```");
        let lines: Vec<_> = std::iter::once(open.as_str())
            .chain(std::iter::repeat_n(body.as_str(), 64))
            .chain([close.as_str()])
            .map(|line| line.encode_utf16().collect::<Vec<_>>())
            .collect();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = parsers.full_editor(&text);
        assert_eq!(
            parsers.overlays(&state, true),
            row["overlays"],
            "{}",
            row["name"]
        );
    }
}

#[test]
fn string_miss_spans_keep_the_pinned_ranges_across_quote_and_list_gaps() {
    let parsers = parsers();
    let segment = "\\\"".repeat(64) + "😀";
    for row in rows().filter(|r| r["name"] == "string scan") {
        let (start, prefix) = if row["mode"] == "quote" {
            ("> ", "> ")
        } else {
            ("- ", "  ")
        };
        let mut lines = vec![format!("{start}```wast").encode_utf16().collect::<Vec<_>>()];
        for i in 0..40 {
            let mut line: Vec<_> = prefix.encode_utf16().collect();
            if i == 0 {
                line.push(u16::from(b'"'));
            }
            line.extend(segment.encode_utf16());
            if i == 39 {
                line.extend(serde_json::from_value::<Vec<u16>>(row["tail"].clone()).unwrap());
            }
            lines.push(line);
        }
        lines.push(format!("{prefix}```").encode_utf16().collect());
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = parsers.full_editor(&text);
        assert_eq!(
            parsers.overlays(&state, true),
            row["overlays"],
            "{} {}",
            row["mode"],
            row["tail"]
        );
    }
}
