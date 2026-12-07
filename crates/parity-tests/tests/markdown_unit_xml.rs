use std::{ops::Range, sync::Arc};

use codemirror_rs::{
    Assoc, LanguageData,
    language::{
        HighlightTag, TagModifier,
        lezer::{
            LANGUAGE_DATA, LanguageFacet, ParseError, SyntaxNode, style_tags,
            unit_highlight_snapshot,
        },
        markdown::{
            MarkdownUnitCodeConfig, MarkdownUnitCodeParser::Xml, markdown_syntax_utf16,
            markdown_utf16_with_code_languages,
        },
        utf16::{BracketConfig, foldable, match_brackets},
        xml::xml_syntax_utf16,
    },
    language_data::{NativeLanguage, xml_language},
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/markdown_unit_xml.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn bounds(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn ranges(value: &Value) -> Vec<Range<usize>> {
    serde_json::from_value::<Vec<[usize; 2]>>(value.clone())
        .unwrap()
        .into_iter()
        .map(|[from, to]| from..to)
        .collect()
}

fn rows(root: SyntaxNode<'_>) -> Vec<Value> {
    let mut rows = Vec::new();
    let mut pending = vec![(0, root)];
    while let Some((depth, node)) = pending.pop() {
        let [from, to] = bounds(node.range());
        rows.push(json!([depth, node.term(), node.name(), from, to]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    rows
}

#[test]
fn exact_xml_range_scans_match_the_pins() {
    let header = fixture().next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in [
        "@codemirror/lang-xml",
        "@lezer/xml",
        "@codemirror/lang-markdown",
        "@lezer/lr",
    ] {
        let package = packages
            .iter()
            .find(|package| package["name"] == name)
            .unwrap();
        let expected = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|table| manifest[table].as_array().unwrap())
            .find(|entry| entry["name"] == name)
            .unwrap();
        for field in ["version", "integrity", "commit"] {
            assert_eq!(package[field], expected[field], "{name}: {field}");
        }
    }
    let stock = xml_language();
    let strict = stock.configure(Some(true), None);
    for row in fixture().filter(|row| row["kind"] == "range") {
        let source: Vec<u16> = serde_json::from_value(row["source"].clone()).unwrap();
        let ranges = ranges(&row["ranges"]);
        let origin = ranges[0].start;
        let mut changed = source.clone();
        for pair in ranges.windows(2) {
            changed[pair[0].end..pair[1].start].fill(b'<' as u16);
        }
        for (language, mode) in [(stock, "permissive"), (&strict, "strict")] {
            for source in [&source, &changed] {
                let got = match language.parse_utf16_ranges(source, &ranges) {
                    Ok(tree) => {
                        assert_eq!(tree.root().range(), 0..ranges.last().unwrap().end - origin);
                        assert!(!tree.has_incremental_state());
                        json!({"rows": rows(tree.root_at(origin).unwrap())})
                    }
                    Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
                    Err(error) => panic!("{} {mode}: {error}", row["name"]),
                };
                assert_eq!(got, row[mode], "{} {mode}", row["name"]);
            }
        }
    }
    for bad in [&[3..4, 2..3][..], &[0..0, 1..2], &[0..2, 3..6]] {
        let last = bad.last().unwrap();
        let invalid = if bad[0].is_empty() { &bad[0] } else { last };
        assert!(matches!(strict.parse_utf16_ranges(&[32; 5], bad),
            Err(ParseError::InvalidInputRange { offset, end }) if (offset, end) == (invalid.start, invalid.end)));
    }
}

fn to_text(row: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn check(state: &EditorState, expected: &Value) {
    let label = &expected["name"];
    assert_eq!(
        state.text().to_lines(),
        to_text(expected).to_lines(),
        "{label}: stored lines"
    );
    assert!(
        xml_syntax_utf16(state).unwrap().is_none(),
        "no whole-document XML attachment"
    );
    let syntax = markdown_syntax_utf16(state).unwrap().unwrap();
    let len = state.text().len();
    assert_eq!(syntax.root().range(), 0..len);
    let paint = unit_highlight_snapshot(state).unwrap().unwrap();
    let overlays: Vec<_> = syntax.code_overlays().iter().map(|overlay| {
        for range in overlay.included_ranges() {
            assert_eq!(paint.highlight_context(range.clone()), overlay.tree().highlight_context());
        }
        for pair in overlay.included_ranges().windows(2) {
            assert!(pair[0].end < pair[1].start);
            assert_ne!(paint.highlight_context(pair[0].end..pair[1].start), overlay.tree().highlight_context());
            let inside_gap = pair[0].end + 1;
            assert!(inside_gap < pair[1].start);
            assert!(syntax.code_overlay_at(inside_gap, Assoc::After).is_none());
        }
        assert_eq!(overlay.tree().highlight_context().unwrap().language(), NativeLanguage::Xml.highlight_id());
        json!({"host": bounds(overlay.host_range()), "ranges": overlay.included_ranges().iter().cloned().map(bounds).collect::<Vec<_>>(), "nodes": rows(overlay.root_in_source())})
    }).collect();
    assert_eq!(
        json!(overlays),
        expected["overlays"],
        "{label}: XML overlays"
    );
    let found: Vec<_> = xml_language()
        .find_regions_utf16(state)
        .unwrap()
        .into_iter()
        .map(bounds)
        .collect();
    assert_eq!(json!(found), expected["regions"], "{label}: XML regions");
    let mut active = expected["active"].as_str().unwrap().chars();
    for at in 0..=len {
        for side in [Assoc::Before, Assoc::After] {
            let want = active.next().unwrap();
            let data = state.language_data_at::<&str>("probe", at, side).unwrap();
            assert_eq!(
                data.as_slice(),
                match want {
                    'C' => &["styled"][..],
                    'X' => &["stock"],
                    _ => &[],
                },
                "{label}: data at {at} {side:?}"
            );
            assert_eq!(
                xml_language().is_active_at_utf16(state, at, side).unwrap(),
                want == 'X'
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
                if tag.modifiers() == [TagModifier::Special] {
                    format!("{}.special", tag.name())
                } else {
                    assert!(tag.modifiers().is_empty());
                    HighlightTag::name(tag).to_owned()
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
    assert_eq!(
        json!(highlights),
        expected["highlights"],
        "{label}: highlights"
    );
    let folds: Vec<_> = (1..=state.text().line_count())
        .map(|n| foldable(state, state.text().line(n).unwrap().range).map(bounds))
        .collect();
    assert_eq!(json!(folds), expected["folds"], "{label}: folds");
    for probe in expected["brackets"].as_array().unwrap() {
        let at = serde_json::from_value::<usize>(probe[0].clone()).unwrap();
        let side = if probe[1] == -1 {
            Assoc::Before
        } else {
            Assoc::After
        };
        let hit = match_brackets(state, at, side, BracketConfig::default())
            .unwrap()
            .map(|hit| json!([bounds(hit.start), hit.end.map(bounds), hit.matched]));
        assert_eq!(json!(hit), probe[2], "{label}: bracket at {at} {side:?}");
    }
}

#[test]
fn stored_quote_and_list_fences_publish_exact_xml_snapshots() {
    let stock = xml_language();
    let strict = stock.configure(Some(true), None);
    let facet = LanguageFacet::new(Some(LanguageData::default().with("probe", "styled")));
    let styled = stock.with_node_props(&[
        LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(facet.clone()))),
        style_tags([("OpenTag/TagName", vec![HighlightTag::new("labelName")])]).unwrap(),
    ]);
    let code = MarkdownUnitCodeConfig {
        code_languages: vec![
            ("xml".encode_utf16().collect(), Xml(strict.clone())),
            ("styled".encode_utf16().collect(), Xml(styled)),
        ]
        .into(),
        default_code_language: Some(Xml(stock.clone())),
    };
    let extension = markdown_utf16_with_code_languages(Default::default(), code);
    let mut cases = fixture().filter(|row| row["kind"] == "state");
    let mut expected = cases.next().unwrap();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&to_text(&expected)),
        EditorSelection::single(0, 0),
        Extension::group([
            extension,
            stock.utf16_data(LanguageData::default().with("probe", "stock")),
            StateConfig::new(&[124, 124], false).into(),
        ]),
    )
    .unwrap();
    check(&state, &expected);
    for row in cases {
        let (from, to, insert): (usize, usize, Vec<u16>) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        let changes = ChangeSet::of(
            state.text().len(),
            [Change::new(from..to, Text::from_units(&insert).unwrap())],
        )
        .unwrap();
        let candidate = state
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                ..Default::default()
            }])
            .unwrap();
        if let Some(want) = row["error"].as_u64() {
            assert!(
                matches!(candidate.state(), Err(codemirror_rs::EditError::Configuration(
                codemirror_rs::ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset, .. })
            )) if offset as u64 == want)
            );
            check(&state, &expected);
            continue;
        }
        let next = candidate.state().unwrap();
        let snapshot = markdown_syntax_utf16(next).unwrap().unwrap();
        check(next, &row);
        check(&state, &expected);
        state = candidate.apply().unwrap().state;
        assert!(Arc::ptr_eq(
            &snapshot,
            &markdown_syntax_utf16(&state).unwrap().unwrap()
        ));
        expected = row;
    }
}
