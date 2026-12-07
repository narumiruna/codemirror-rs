use std::ptr;

use codemirror_language::lezer::select_tags;
use codemirror_languages::{
    language::{
        lezer::{
            CLOSED_BY, FOLD, GROUP, INDENT, LANGUAGE_DATA, NodeProp, OPENED_BY, ParseError,
            SyntaxTree,
        },
        lezer_grammar::{lezer_syntax_utf16, parse_raw, parse_raw_utf16},
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser,
            markdown_code_worker_utf16, markdown_syntax_utf16, markdown_utf16_with_code_languages,
        },
    },
    language_data::lezer_language,
};
use codemirror_state::utf16::{EditorSelection, EditorState, Text, TextInput};
use serde_json::{Value, json};

#[test]
fn exact_grammar_source_matches_pinned_utf16_and_utf8_oracles() {
    let mut fixtures = include_str!("fixtures/lezer_raw_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let grammar = parse_raw_utf16(&[], true).unwrap();
    let types = grammar.configured_node_types().unwrap();
    let rows: Vec<_> = types
        .iter()
        .map(|row| {
            assert!(row.prop(&FOLD).is_none());
            assert!(row.prop(&INDENT).is_none());
            assert!(row.prop(&LANGUAGE_DATA).is_none());
            let tags = select_tags(row, std::iter::empty())
                .map(|style| style.tags.iter().map(|tag| tag.name()).collect::<Vec<_>>());
            json!([
                row.term(),
                row.name(),
                row.is_top(),
                row.is_error(),
                row.is_skipped(),
                row.is_anonymous(),
                row.prop(&CLOSED_BY),
                row.prop(&OPENED_BY),
                row.prop(&GROUP),
                tags,
            ])
        })
        .collect();
    assert_eq!(json!(rows), fixtures.next().unwrap()["grammarRows"]);
    let bare_bytes = parse_raw("", true).unwrap();
    assert!(bare_bytes.configured_node_types().unwrap().same_set(types));

    let marker = NodeProp::new();
    let handles = [false, true].map(|strict| {
        lezer_language()
            .configure(Some(strict), Some("unit"))
            .with_node_props(&[marker.add(|row| row.is_top().then_some(7))])
    });
    let empty = Text::from_lines(&[&[]]).unwrap();
    let seeds = handles
        .each_ref()
        .map(|handle| handle.parse_utf16(&empty).unwrap());
    for fixture in fixtures {
        let name = fixture["name"].as_str().unwrap();
        let units = if let Some(source) = fixture["source"].as_str() {
            for (strict, key) in [(true, "strict"), (false, "recovering")] {
                let actual = snapshot(parse_raw(source, strict), &grammar, false);
                assert_eq!(actual, fixture["byte"][key], "{name}: byte {key}");
            }
            source.encode_utf16().collect()
        } else {
            serde_json::from_value::<Vec<u16>>(fixture["units"].clone()).unwrap()
        };
        let lines: Vec<_> = units.split(|&unit| unit == 10).collect();
        let text = Text::from_lines(&lines).unwrap();
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let actual = snapshot(parse_raw_utf16(&units, strict), &grammar, false);
            assert_eq!(actual, fixture["unit"][key], "{name}: unit {key}");
            let at = usize::from(strict);
            let configured = handles[at].parse_utf16(&text);
            if let Ok(tree) = &configured {
                let top = tree.root().node_type().unwrap();
                assert_eq!(top.prop(&marker), Some(&7));
                assert!(top.prop(&LANGUAGE_DATA).is_some());
            }
            let actual = snapshot(configured, &seeds[at], true);
            assert_eq!(
                actual, fixture["unit"][key],
                "{name}: configured unit {key}"
            );
        }
    }
}

#[test]
fn strict_deep_lezer_trees_match_the_pinned_named_layout() {
    let language = lezer_language().configure(Some(true), None);
    let grammar = parse_raw_utf16(&[], true).unwrap();
    let configured = language.parse_utf16(&Text::default()).unwrap();
    let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
    let markdown = markdown_utf16_with_code_languages(
        MarkdownConfig::default(),
        MarkdownUnitCodeConfig {
            code_languages: [(
                units("lezer"),
                MarkdownUnitCodeParser::Lezer(language.clone()),
            )]
            .into(),
            default_code_language: None,
        },
    );
    for line in include_str!("fixtures/lezer_cold_packing.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let n = |field| row[field].as_u64().unwrap() as usize;
        let extra = serde_json::from_value::<Vec<u16>>(row["extra"].clone()).unwrap();
        let units: Vec<_> = "@top Program { "
            .encode_utf16()
            .chain(std::iter::repeat_n(u16::from(b'('), n("depth")))
            .chain([u16::from(b'"')])
            .chain(std::iter::repeat_n(u16::from(b'x'), n("fill")))
            .chain(extra)
            .chain([u16::from(b'"')])
            .chain(std::iter::repeat_n(u16::from(b')'), n("depth")))
            .chain(" }".encode_utf16())
            .collect();
        let same = |tree: &SyntaxTree, scoped, path, expect: &Value| {
            let snapshot = snapshot_tree(tree, if scoped { &configured } else { &grammar }, scoped);
            let nodes = snapshot["nodes"].as_array().unwrap();
            let depth = nodes
                .iter()
                .map(|node| node[0].as_u64().unwrap() as usize)
                .max()
                .unwrap();
            assert_eq!(
                (depth, nodes.len()),
                (
                    expect["maxDepth"].as_u64().unwrap() as usize,
                    expect["nodes"].as_u64().unwrap() as usize
                ),
                "{path}: {row}"
            );
            let hash = serde_json::to_vec(nodes)
                .unwrap()
                .into_iter()
                .fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
                    (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
                });
            assert_eq!(
                format!("{hash:016x}"),
                expect["hash"].as_str().unwrap(),
                "{path}: {row}"
            );
        };
        same(
            &parse_raw_utf16(&units, true).unwrap(),
            false,
            "raw units",
            &row,
        );
        if let Ok(source) = String::from_utf16(&units) {
            same(
                &parse_raw(&source, true).unwrap(),
                false,
                "raw bytes",
                &row["byte"],
            );
        } else {
            assert!(row["byte"].is_null());
        }
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            language.utf16_extension(),
        )
        .unwrap();
        same(
            lezer_syntax_utf16(&state).unwrap().unwrap().tree(),
            true,
            "attachment",
            &row,
        );
        let len = units.len();
        let from = 1015;
        let to = len - 1002;
        let quoted = |part: &[u16]| {
            "> ".encode_utf16()
                .chain(part.iter().copied())
                .collect::<Vec<_>>()
        };
        let lines = [
            "prefix".encode_utf16().collect::<Vec<_>>(),
            Vec::new(),
            "> ```lezer".encode_utf16().collect(),
            quoted(&units[..from]),
            quoted(&units[from..to]),
            quoted(&units[to..]),
            "> ```".encode_utf16().collect(),
        ];
        let doc = Text::from_lines(&lines.each_ref().map(Vec::as_slice)).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            markdown.clone(),
        )
        .unwrap();
        let mut view = codemirror_view::view::utf16::EditorView::new(state);
        for stage in ["initial", "warm"] {
            if stage == "warm" {
                let worker = markdown_code_worker_utf16();
                let ticket = worker
                    .pending(&view)
                    .unwrap()
                    .expect("deep fence has a pending tail");
                worker.run(&mut view, &ticket, usize::MAX, ()).unwrap();
            }
            let syntax = markdown_syntax_utf16(view.state()).unwrap().unwrap();
            if stage == "initial" {
                assert_eq!(json!(syntax.parsed_to()), row["initial"]["coverage"]);
            }
            let [mount] = syntax.code_overlays() else {
                panic!("expected one Lezer grammar mount: {stage}")
            };
            let ranges = mount
                .included_ranges()
                .iter()
                .map(|r| [r.start, r.end])
                .collect::<Vec<_>>();
            let ranged = &row[stage];
            assert_eq!(json!(ranges), ranged["ranges"]);
            assert_eq!(
                mount.tree().root().range(),
                0..ranged["len"].as_u64().unwrap() as usize
            );
            same(mount.tree(), true, stage, ranged);
        }
        let mut job = language.parse_job_utf16(units);
        let output = loop {
            let step = job.advance(len, 127).unwrap();
            assert!(step.rounds <= 127);
            if let Some(output) = step.output {
                break output;
            }
            assert!(step.rounds > 0);
        };
        assert!(output.complete);
        assert_eq!(output.parsed_to, len);
        same(&output.tree, true, "owned EOF", &row);
    }
}

fn snapshot(parsed: Result<SyntaxTree, ParseError>, grammar: &SyntaxTree, scoped: bool) -> Value {
    match parsed {
        Ok(tree) => snapshot_tree(&tree, grammar, scoped),
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => panic!("unexpected native parser error: {error}"),
    }
}

fn snapshot_tree(tree: &SyntaxTree, grammar: &SyntaxTree, scoped: bool) -> Value {
    assert_eq!(tree.highlight_context().is_some(), scoped);
    let types = tree.configured_node_types().unwrap();
    assert!(types.same_set(grammar.configured_node_types().unwrap()));
    let mut nodes = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        assert_eq!(node.language_id().is_some(), scoped);
        assert!(ptr::eq(
            node.node_type().unwrap(),
            types.get(node.term()).unwrap()
        ));
        let range = node.range();
        nodes.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end,
            node.is_error(),
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!({"nodes": nodes})
}
