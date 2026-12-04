//! Pin WAST block-comment boundaries through the raw, synchronous, and owned paths.

use codemirror_rs::{
    EditorState, Text,
    language::{
        lezer::SyntaxTree,
        wast::{WastDocument, WastUnitParseJob, parse_raw, parse_raw_utf16, wast_syntax_utf16},
    },
    language_data::{NativeSyntax, attached_language_snapshot, wast_language},
    utf16,
};
use serde_json::Value;

type Row = (usize, u16, usize, usize);

fn rows(tree: &SyntaxTree, project: impl Fn(usize) -> usize) -> Vec<Row> {
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push((depth, node.term(), project(range.start), project(range.end)));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    rows
}

fn editor_rows(doc: &WastDocument, source: &str) -> Vec<Row> {
    let mut pending = vec![(0, doc.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push((
            depth,
            node.node_type().term(),
            unit_len(source, range.start),
            unit_len(source, range.end),
        ));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    rows
}

fn unit_len(source: &str, end: usize) -> usize {
    source[..end].encode_utf16().count()
}

fn number(row: &Value, key: &str) -> usize {
    row[key].as_u64().unwrap().try_into().unwrap()
}

fn fixtures() -> impl Iterator<Item = (Value, Vec<u16>)> {
    include_str!("fixtures/wast_block_comment_memo.jsonl")
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            let middle: Vec<u16> = serde_json::from_value(row["middle"].clone()).unwrap();
            let units = "(;"
                .repeat(number(&row, "prefix"))
                .encode_utf16()
                .chain(middle)
                .chain("(;".repeat(number(&row, "rest")).encode_utf16())
                .chain(row["suffix"].as_str().unwrap().encode_utf16())
                .collect();
            (row, units)
        })
}

fn assert_pinned(fixture: &Value, path: &str, rows: &[Row]) {
    let name = &fixture["name"];
    assert_eq!(rows.len(), number(fixture, "nodes"), "{path}: {name}");
    assert_eq!(
        rows.iter().filter(|row| row.1 == 0).count(),
        number(fixture, "errors"),
        "{path}: {name}"
    );
    let hash = serde_json::to_vec(rows)
        .unwrap()
        .into_iter()
        .fold(0xcbf29ce484222325u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
    assert_eq!(
        format!("{hash:016x}"),
        fixture["hash"].as_str().unwrap(),
        "{path}: {name}"
    );
}

fn check_bytes(path: &str, parse: impl Fn(&str) -> Vec<Row>) {
    for (fixture, units) in fixtures() {
        if let Ok(source) = String::from_utf16(&units) {
            assert_pinned(&fixture, path, &parse(&source));
        }
    }
}

fn check_units(path: &str, parse: impl Fn(&[u16]) -> Vec<Row>) {
    for (fixture, units) in fixtures() {
        assert_pinned(&fixture, path, &parse(&units));
    }
}

#[test]
fn raw_bytes() {
    check_bytes("raw bytes", |source| {
        rows(&parse_raw(source, false).unwrap(), |end| {
            unit_len(source, end)
        })
    });
}

#[test]
fn raw_units() {
    check_units("raw units", |units| {
        rows(&parse_raw_utf16(units, false).unwrap(), |at| at)
    });
}

#[test]
fn synchronous_bytes() {
    check_bytes("synchronous bytes", |source| {
        let state = EditorState::with_extensions(source, wast_language().extension()).unwrap();
        let snapshot = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Wast(doc) = snapshot.syntax() else {
            panic!("expected WAST syntax");
        };
        editor_rows(doc, source)
    });
}

#[test]
fn synchronous_units() {
    check_units("synchronous units", |units| {
        let state = utf16::EditorState::new_with_extensions(
            utf16::TextInput::Units(units),
            utf16::EditorSelection::single(0, 0),
            wast_language().utf16_extension(),
        )
        .unwrap();
        rows(wast_syntax_utf16(&state).unwrap().unwrap().tree(), |at| at)
    });
}

#[test]
fn owned_bytes() {
    check_bytes("owned bytes", |source| {
        let mut job = wast_language().parse_job(Text::new(source));
        for _ in 0..source.len() + 2 {
            let step = job.advance(source.len(), 17).unwrap();
            assert!(step.rounds <= 17);
            if let Some(output) = step.output {
                assert!(output.complete);
                assert_eq!(output.parsed_to, source.len());
                return rows(&output.tree, |end| unit_len(source, end));
            }
            assert!(step.rounds > 0);
        }
        panic!("WAST job did not finish");
    });
}

fn finish_units(job: &mut WastUnitParseJob, end: usize) -> Vec<Row> {
    for _ in 0..end + 2 {
        let step = job.advance(end, 17).unwrap();
        assert!(step.rounds <= 17);
        if let Some(output) = step.output {
            assert!(output.complete);
            assert_eq!(output.parsed_to, end);
            return rows(&output.tree, |at| at);
        }
        assert!(step.rounds > 0);
    }
    panic!("WAST job did not finish");
}

#[test]
fn owned_units() {
    check_units("owned units", |units| {
        finish_units(
            &mut wast_language().parse_job_utf16(units.to_vec()),
            units.len(),
        )
    });
}

#[test]
fn rebind_checks_rejected_units_and_eof_after_memo_hits() {
    let language = wast_language();
    let mut before: Vec<_> = "(;".repeat(64).encode_utf16().collect();
    before.extend([0xd800, u16::from(b'x')]);
    let read_end = before.len();
    before.extend("(;".repeat(64).encode_utf16());
    let mut job = language.parse_job_utf16(before.clone());
    let stage = job.advance(8, 17).unwrap();
    assert!(!stage.output.unwrap().complete);
    assert!(stage.rounds > 1);

    let mut after = before[..read_end].to_vec();
    after.extend("(;x;) (i32)".encode_utf16());
    let mut tampered = after.clone();
    tampered[read_end - 1] = 0xdc00; // A low surrogate would keep the DFA running.
    assert!(!job.rebind_unread_tail(tampered, read_end));
    assert!(!job.rebind_unread_tail(after.clone(), read_end - 1));
    assert!(job.rebind_unread_tail(after.clone(), read_end));
    assert_eq!(
        finish_units(&mut job, after.len()),
        rows(&parse_raw_utf16(&after, false).unwrap(), |at| at)
    );

    let to_eof: Vec<_> = "(;".repeat(64).encode_utf16().collect();
    let mut job = language.parse_job_utf16(to_eof.clone());
    assert!(!job.advance(8, 17).unwrap().output.unwrap().complete);
    let mut closed = to_eof.clone();
    closed.extend(";)".encode_utf16());
    assert!(!job.rebind_unread_tail(closed, to_eof.len() - 1));
    assert_eq!(
        finish_units(&mut job, to_eof.len()),
        rows(&parse_raw_utf16(&to_eof, false).unwrap(), |at| at)
    );
}
