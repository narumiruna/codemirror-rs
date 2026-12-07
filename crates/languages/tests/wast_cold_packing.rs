use codemirror_languages::{
    language::{
        lezer::SyntaxTree,
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser,
            markdown_code_worker_utf16, markdown_syntax_utf16, markdown_utf16_with_code_languages,
            markdown_utf16_with_deferred_code_languages,
        },
        wast::{parse_raw, parse_raw_utf16},
    },
    language_data::wast_language,
};
use codemirror_state::utf16::{EditorSelection, EditorState, Text, TextInput};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};
use std::sync::Arc;

struct Case {
    name: String,
    nesting: usize,
    fill: usize,
    extra: Vec<u16>,
    max_depth: usize,
    nodes: usize,
    hash: String,
    byte_hash: Option<String>,
}

fn cases() -> impl Iterator<Item = (Case, Vec<u16>)> {
    include_str!("fixtures/wast_cold_packing.jsonl")
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            let number = |key: &str| row[key].as_u64().unwrap() as usize;
            let case = Case {
                name: row["name"].as_str().unwrap().to_owned(),
                nesting: number("nesting"),
                fill: number("fill"),
                extra: serde_json::from_value(row["extra"].clone()).unwrap(),
                max_depth: number("max_depth"),
                nodes: number("nodes"),
                hash: row["hash"].as_str().unwrap().to_owned(),
                byte_hash: row["byte_hash"].as_str().map(str::to_owned),
            };
            let units = std::iter::repeat_n(u16::from(b'('), case.nesting)
                .chain([u16::from(b'"')])
                .chain(std::iter::repeat_n(u16::from(b'x'), case.fill))
                .chain(case.extra.iter().copied())
                .chain([u16::from(b'"')])
                .chain(std::iter::repeat_n(u16::from(b')'), case.nesting))
                .collect();
            (case, units)
        })
}

fn rows(tree: &SyntaxTree) -> Vec<(usize, u16, usize, usize)> {
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push((depth, node.term(), range.start, range.end));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    rows
}

fn assert_pinned(case: &Case, tree: &SyntaxTree, len: usize) {
    assert_eq!(tree.root().range(), 0..len, "{}", case.name);
    assert_signature(tree, (case.max_depth, case.nodes), &case.hash, &case.name);
}

fn assert_signature(tree: &SyntaxTree, shape: (usize, usize), signature: &str, name: &str) {
    let rows = rows(tree);
    assert_eq!(
        (rows.iter().map(|row| row.0).max().unwrap(), rows.len()),
        shape,
        "{name}"
    );
    let hash = serde_json::to_vec(&rows)
        .unwrap()
        .into_iter()
        .fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    assert_eq!(format!("{hash:016x}"), signature, "{name}");
}

#[test]
fn raw_wast_units_match_the_pinned_named_view() {
    for (case, units) in cases() {
        assert_pinned(&case, &parse_raw_utf16(&units, true).unwrap(), units.len());
    }
}

#[test]
fn raw_wast_bytes_project_the_pinned_named_view() {
    for (case, units) in cases() {
        let Ok(input) = String::from_utf16(&units) else {
            assert!(case.byte_hash.is_none());
            continue;
        };
        let tree = parse_raw(&input, true).unwrap();
        assert_eq!(tree.root().range(), 0..input.len(), "{}", case.name);
        assert_signature(
            &tree,
            (case.max_depth, case.nodes),
            case.byte_hash.as_deref().unwrap(),
            &case.name,
        );
    }
}

#[test]
fn owned_wast_units_match_the_pinned_named_view_at_eof() {
    let language = wast_language().configure(Some(true), None);
    for (case, units) in cases() {
        let len = units.len();
        let mut job = language.parse_job_utf16(units);
        let output = loop {
            let step = job.advance(len, 113).unwrap();
            assert!(step.rounds <= 113);
            if let Some(output) = step.output {
                break output;
            }
            assert!(step.rounds > 0);
        };
        assert!(output.complete);
        assert_eq!(output.parsed_to, len);
        assert_pinned(&case, &output.tree, len);
    }
}

#[test]
fn configured_markdown_wast_ranges_match_the_pinned_named_view() {
    let parser = MarkdownUnitCodeParser::Wast(wast_language().configure(Some(true), None));
    let direct = markdown_utf16_with_deferred_code_languages(
        MarkdownConfig::default(),
        Arc::new(|_| None),
        Some(parser.clone()),
    );
    let extension = markdown_utf16_with_code_languages(
        MarkdownConfig::default(),
        MarkdownUnitCodeConfig {
            code_languages: [("wast".encode_utf16().collect(), parser)].into(),
            default_code_language: None,
        },
    );
    for line in include_str!("fixtures/wast_cold_ranged.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        let number = |key: &str| row[key].as_u64().unwrap() as usize;
        let name = row["name"].as_str().unwrap();
        let mut fence = vec![units("```wast")];
        let opens = vec![u16::from(b'('); number("depth")];
        let closes = vec![u16::from(b')'); number("depth")];
        let atom = [u16::from(b'"')]
            .into_iter()
            .chain(std::iter::repeat_n(u16::from(b'x'), 1021))
            .chain([0xd83d, 0xde00, 92, 0xd800, u16::from(b'"')]);
        if row["breaks"] == true {
            fence.push(opens[..1000].to_vec());
            fence.push(
                opens[1000..]
                    .iter()
                    .copied()
                    .chain(atom)
                    .chain(closes[..1000].iter().copied())
                    .collect(),
            );
            fence.push(closes[1000..].to_vec());
        } else {
            fence.push(opens.into_iter().chain(atom).chain(closes).collect());
        }
        fence.push(units("```"));
        let lines = [units("prefix"), Vec::new()]
            .into_iter()
            .chain(fence.into_iter().map(|line| {
                if row["quoted"] == true {
                    units("> ").into_iter().chain(line).collect()
                } else {
                    line
                }
            }))
            .collect::<Vec<_>>();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = |extension| {
            EditorState::new_with_extensions(
                TextInput::Text(&doc),
                EditorSelection::single(0, 0),
                extension,
            )
            .unwrap()
        };
        let check = |s: &EditorState, expected: &Value| {
            let syntax = markdown_syntax_utf16(s).unwrap().unwrap();
            let [mount] = syntax.code_overlays() else {
                panic!("{name}: expected one WAST mount")
            };
            let ranges: Vec<_> = mount
                .included_ranges()
                .iter()
                .map(|r| [r.start, r.end])
                .collect();
            assert_eq!(json!(ranges), expected["ranges"], "{name}");
            assert_eq!(
                json!(mount.tree().root().range().end),
                expected["len"],
                "{name}"
            );
            assert_signature(
                mount.tree(),
                serde_json::from_value(json!([expected["max_depth"], expected["nodes"]])).unwrap(),
                expected["hash"].as_str().unwrap(),
                name,
            );
        };
        check(&state(direct.clone()), &row);
        let seed = state(extension.clone());
        check(&seed, &row["initial"]);
        let mut view = EditorView::new(seed.clone());
        let worker = markdown_code_worker_utf16();
        let ticket = worker.pending(&view).unwrap().unwrap();
        assert!(
            worker
                .run(&mut view, &ticket, usize::MAX, ())
                .unwrap()
                .unwrap()
                .published
        );
        check(view.state(), &row["idle"]);
        assert!(worker.pending(&view).unwrap().is_none());
        check(&seed, &row["initial"]);
    }
}

#[test]
fn strict_cutoff_packs_the_tree_and_leaves_the_tape_live() {
    let (case, units) = cases().next().unwrap();
    let len = units.len();
    let language = wast_language().configure(Some(true), None);
    let mut job = language.parse_job_utf16(units);
    // Consuming the final ')' reaches this cutoff before the real EOF round
    // reduces the remaining stack. The pin packs both to the same named view.
    let prefix = job.advance(len - 1, len + 1).unwrap().output.unwrap();
    assert!(!prefix.complete);
    assert_eq!(prefix.parsed_to, len - 1);
    assert_eq!(prefix.tree.root().range(), 0..len);
    assert_pinned(&case, &prefix.tree, len);

    let output = job.advance(len, 1).unwrap().output.unwrap();
    assert!(output.complete);
    assert_pinned(&case, &output.tree, len);
}
