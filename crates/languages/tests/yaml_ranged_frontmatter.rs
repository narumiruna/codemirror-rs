use codemirror_autocomplete::autocomplete::utf16::completion_sources_at;
use codemirror_languages::{
    language::{
        css::{css_language, utf16::css_completion_support},
        lezer::{ParseError, SyntaxTree},
        utf16::{IndentContext, get_indentation},
        yaml::frontmatter_language::utf16::{
            YamlUnitFrontmatter, YamlUnitFrontmatterLanguage, yaml_frontmatter_syntax_utf16,
        },
    },
    language_data::json_language,
};
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput,
};
use serde_json::{Value, json};
use std::ops::Range;

fn body(source: &[u16], ranges: &[Range<usize>]) -> Result<SyntaxTree, ParseError> {
    if source.windows(3).any(|s| s == b"css".map(u16::from)) {
        css_language().parse_utf16_ranges(source, ranges)
    } else {
        json_language().parse_utf16_ranges(source, ranges)
    }
}

fn rows(tree: &SyntaxTree) -> Vec<Value> {
    let mut result = vec![];
    let mut pending = vec![(0usize, tree.root())];
    while let Some((depth, n)) = pending.pop() {
        result.push(json!([depth, n.name(), n.range().start, n.range().end]));
        pending.extend(n.children().rev().map(|c| (depth + 1, c)));
    }
    result
}

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/yaml_ranged_frontmatter.jsonl")
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
}

#[test]
fn outer_tree_punches_gaps_in_direct_mounts() {
    for row in fixtures().filter(|r| r["units"].is_array()) {
        let source: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let ranges: Vec<[usize; 2]> = serde_json::from_value(row["ranges"].clone()).unwrap();
        let ranges: Vec<_> = ranges.into_iter().map(|[a, b]| a..b).collect();
        let mut calls = vec![];
        let parsed = YamlUnitFrontmatter::parse_ranges(&source, &ranges, |s, r| {
            calls.push(json!([
                s,
                r.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>()
            ]));
            body(s, r)
        })
        .unwrap();
        assert_eq!(json!(calls), row["calls"], "{ranges:?}");
        assert_eq!(json!(rows(&parsed.wrapper)), row["outer"], "{ranges:?}");
        let mounts: Vec<_> = [("FrontmatterContent", parsed.header), ("Body", parsed.body)]
            .into_iter()
            .filter_map(|(name, m)| {
                m.map(|m| json!([name, m.range.start, m.range.end, rows(&m.tree)]))
            })
            .collect();
        assert_eq!(json!(mounts), row["mounts"], "{ranges:?}");
        let strict = json_language().configure(Some(true), None);
        let error = YamlUnitFrontmatter::parse_ranges(&source, &ranges, |s, r| {
            strict.parse_utf16_ranges(s, r)
        })
        .err()
        .map(|e| match e {
            ParseError::UnexpectedToken { offset, .. } => offset,
            other => panic!("unexpected parse error: {other:?}"),
        });
        assert_eq!(json!(error), row["strictError"], "{ranges:?}");
    }
}

fn check_state(state: &EditorState, step: &Value) {
    let tree = yaml_frontmatter_syntax_utf16(state).unwrap().unwrap();
    assert_eq!(tree.body.as_ref().unwrap().tree.root().name(), step["body"]);
    let positions: Vec<usize> = serde_json::from_value(step["positions"].clone()).unwrap();
    let cx = IndentContext::new(state, Default::default()).unwrap();
    let indents: Vec<_> = positions
        .iter()
        .map(|&p| get_indentation(&cx, p).unwrap())
        .collect();
    assert_eq!(json!(indents), step["indent"]);
    let completion: Vec<Vec<_>> = positions
        .iter()
        .map(|&p| {
            completion_sources_at(state, p)
                .unwrap()
                .into_iter()
                .map(|source| {
                    source(state, p, true).unwrap().map(|r| {
                        json!([
                            r.from,
                            r.options
                                .iter()
                                .map(|o| String::from_utf16(&o.label).unwrap())
                                .collect::<Vec<_>>()
                        ])
                    })
                })
                .collect()
        })
        .collect();
    assert_eq!(json!(completion), step["completion"]);
}

#[test]
fn mounted_parser_and_forwarded_support_follow_header_edits() {
    for row in fixtures().filter(|r| r["source"].is_string()) {
        let mut source = row["source"].as_str().unwrap().to_owned();
        let parser = YamlUnitFrontmatterLanguage::new_ranged(body);
        let mut extensions = vec![parser.extension()];
        if row["support"] == true {
            extensions.push(css_completion_support());
        }
        let mut state = EditorState::new_with_extensions(
            TextInput::Units(&source.encode_utf16().collect::<Vec<_>>()),
            EditorSelection::single(0, 0),
            Extension::group(extensions),
        )
        .unwrap();
        let original = state.clone();
        check_state(&state, &row["steps"][0]);
        for ((needle, insert), step) in [("css", "json"), ("json", "css"), ("--tone:", "--shade:")]
            .into_iter()
            .zip(&row["steps"].as_array().unwrap()[1..])
        {
            let at = source.find(needle).unwrap();
            let range = at..at + needle.len();
            let change = Change::new(
                range.clone(),
                Text::from_units(&insert.encode_utf16().collect::<Vec<_>>()).unwrap(),
            );
            let edits = ChangeSet::of(state.text().len(), [change]).unwrap();
            state = state.update(&edits, None).unwrap().state;
            source.replace_range(range, insert);
            check_state(&state, step);
        }
        check_state(&original, &row["steps"][0]);
    }
}
