use std::{
    ops::Range,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    Assoc, LanguageData,
    language::{
        HighlightTag, TagModifier,
        lezer::{
            LANGUAGE_DATA, LanguageFacet, NodeProp, SyntaxNode, style_tags, unit_highlight_snapshot,
        },
        lezer_grammar::lezer_syntax_utf16,
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser::Lezer,
            commonmark_utf16_extension, markdown_syntax_utf16,
            markdown_utf16_with_code_language_resolver, markdown_utf16_with_code_languages,
        },
    },
    language_data::{LezerLanguage, lezer_language},
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionChanges, TransactionSpec, commands::CommentTokens,
    },
};
use serde_json::{Value, json};

const REPLAY: &str = include_str!("fixtures/markdown_unit_lezer.jsonl");

fn stored(row: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn bounds(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

struct Parsers {
    named: LezerLanguage,
    fallback: LezerLanguage,
    marker: NodeProp<&'static str>,
    facet: LanguageFacet,
}

impl Parsers {
    fn new() -> Self {
        let marker = NodeProp::new();
        let facet = LanguageFacet::new(Some(LanguageData::default().with("probe", "named")));
        let data = facet.clone();
        Self {
            named: lezer_language().with_node_props(&[
                marker.add(|row| (row.name() == "Grammar").then_some("named")),
                LANGUAGE_DATA.add(move |row| (row.name() == "Grammar").then(|| Some(data.clone()))),
                style_tags([(
                    "RuleDeclaration/RuleName",
                    vec![HighlightTag::new("labelName")],
                )])
                .unwrap(),
            ]),
            fallback: lezer_language().with_node_props(&[
                marker.add(|row| (row.name() == "Grammar").then_some("fallback"))
            ]),
            marker,
            facet,
        }
    }

    fn config(&self, strict: bool) -> MarkdownUnitCodeConfig {
        let named = Lezer(self.named.configure(Some(strict), None));
        MarkdownUnitCodeConfig {
            code_languages: vec![
                ("lezer".encode_utf16().collect(), named.clone()),
                (vec![0xd800], named),
            ]
            .into(),
            default_code_language: Some(Lezer(self.fallback.clone())),
        }
    }
}

fn editor(text: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(0, 0),
        Extension::group([
            extension,
            lezer_language().utf16_data(LanguageData::default().with("probe", "fallback")),
        ]),
    )
    .unwrap()
}

fn node_rows(node: SyntaxNode<'_>, depth: usize, rows: &mut Vec<Value>) {
    let [from, to] = bounds(node.range());
    rows.push(json!([depth, node.term(), node.name(), from, to]));
    for child in node.children() {
        node_rows(child, depth + 1, rows);
    }
}

fn check(state: &EditorState, parsers: &Parsers, row: &Value) {
    let label = row["name"].as_str().unwrap();
    assert_eq!(
        state.text().to_lines(),
        stored(row).to_lines(),
        "{label} text"
    );
    assert!(lezer_syntax_utf16(state).unwrap().is_none());
    let syntax = markdown_syntax_utf16(state).unwrap().unwrap();
    let len = state.text().len();
    assert_eq!(syntax.root().range(), 0..len);
    let paint = unit_highlight_snapshot(state).unwrap().unwrap();
    let overlays: Vec<_> = syntax.code_overlays().iter().map(|overlay| {
        let root = overlay.root_in_source();
        let row = root.node_type().unwrap();
        let marker = *row.prop(&parsers.marker).unwrap();
        let facet = if marker == "named" { &parsers.facet } else { lezer_language().data_facet() };
        assert!(row.data_facet() == Some(facet));
        let mut nodes = Vec::new();
        node_rows(root, 0, &mut nodes);
        let ranges = overlay.included_ranges();
        let context = overlay.tree().highlight_context();
        for range in ranges {
            assert_eq!(paint.highlight_context(range.clone()), context);
        }
        for pair in ranges.windows(2).filter(|pair| pair[0].end < pair[1].start) {
            assert_ne!(paint.highlight_context(pair[0].end..pair[1].start), context);
        }
        json!({"kind": overlay.host_kind().name(), "host": bounds(overlay.host_range()),
            "ranges": ranges.iter().cloned().map(bounds).collect::<Vec<_>>(), "nodes": nodes, "marker": marker})
    }).collect();
    assert_eq!(json!(overlays), row["overlays"], "{label} overlays");
    let regions: Vec<_> = lezer_language()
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
            let line_comment = comments.first().and_then(|tokens| tokens.line.as_deref());
            assert_eq!(
                data.first().copied(),
                match want {
                    'N' => Some("named"),
                    'F' => Some("fallback"),
                    _ => None,
                },
                "{label} metadata at {at} {side:?}"
            );
            assert_eq!(data.len(), usize::from(matches!(want, 'N' | 'F')));
            assert_eq!(
                line_comment == Some(&[47, 47]),
                matches!(want, 'L' | 'F'),
                "{label} comments at {at} {side:?}"
            );
            assert_eq!(
                lezer_language()
                    .is_active_at_utf16(state, at, side)
                    .unwrap(),
                want == 'F',
                "{label} presence at {at} {side:?}"
            );
        }
    }
    assert!(active.next().is_none());
    let mut highlights: Vec<(usize, usize, String)> = Vec::new();
    for span in paint.highlights(0..len).unwrap() {
        let style = span
            .tags
            .iter()
            .map(|tag| {
                if tag.modifiers() == [TagModifier::Definition] {
                    format!("{}.definition", tag.name())
                } else {
                    assert!(tag.modifiers().is_empty());
                    tag.name().to_owned()
                }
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
}

fn rules(parsers: &Parsers, strict: bool) -> Extension {
    markdown_utf16_with_code_languages(MarkdownConfig::default(), parsers.config(strict))
}

#[test]
fn replays_pinned_lossless_lezer_code_mounts() {
    let mut rows = REPLAY
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in [
        "@codemirror/lang-markdown",
        "@codemirror/lang-lezer",
        "@lezer/markdown",
        "@lezer/lezer",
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
    let parsers = Parsers::new();
    let bare = rows.next().unwrap();
    check(
        &editor(&stored(&bare), commonmark_utf16_extension()),
        &parsers,
        &bare,
    );
    let configured = rows.next().unwrap();
    let doc = stored(&configured);
    check(&editor(&doc, rules(&parsers, false)), &parsers, &configured);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let observed = calls.clone();
    let config = parsers.config(false);
    let install = markdown_utf16_with_code_language_resolver(
        MarkdownConfig::default(),
        Arc::new(move |word| {
            observed.lock().unwrap().push(word.to_vec());
            config
                .code_languages
                .iter()
                .find_map(|(key, parser)| (key == word).then(|| parser.clone()))
        }),
        config.default_code_language.clone(),
    );
    check(&editor(&doc, install), &parsers, &configured);
    assert_eq!(json!(*calls.lock().unwrap()), configured["calls"]);

    let initial = rows.next().unwrap();
    let mut state = editor(&stored(&initial), rules(&parsers, true));
    check(&state, &parsers, &initial);
    let mut prior = initial;
    for row in rows {
        if row["name"] == "permissive recovery" {
            check(
                &editor(&stored(&row), rules(&parsers, false)),
                &parsers,
                &row,
            );
            continue;
        }
        let [from, to, insert]: [Value; 3] = serde_json::from_value(row["edit"].clone()).unwrap();
        let from = serde_json::from_value::<usize>(from).unwrap();
        let to = serde_json::from_value::<usize>(to).unwrap();
        let insert =
            Text::from_units(&serde_json::from_value::<Vec<u16>>(insert).unwrap()).unwrap();
        let changes = ChangeSet::of(state.text().len(), [Change::new(from..to, insert)]).unwrap();
        let candidate = state
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                ..Default::default()
            }])
            .unwrap();
        if let Some(offset) = row["error"].as_u64() {
            assert!(
                matches!(candidate.state(), Err(codemirror_rs::EditError::Configuration(
                codemirror_rs::ConfigurationError::StrictSyntax(codemirror_rs::language::lezer::ParseError::UnexpectedToken { offset: got, .. })
            )) if got == offset as usize)
            );
            check(&state, &parsers, &prior);
            continue;
        }
        let snapshot = markdown_syntax_utf16(candidate.state().unwrap())
            .unwrap()
            .unwrap();
        let next = candidate.apply().unwrap().state;
        assert!(Arc::ptr_eq(
            &snapshot,
            &markdown_syntax_utf16(&next).unwrap().unwrap()
        ));
        check(&next, &parsers, &row);
        check(&state, &parsers, &prior);
        state = next;
        prior = row;
    }
}
