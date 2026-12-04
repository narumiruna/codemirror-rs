use std::iter::Peekable;

use codemirror_state::{Assoc, EditError, utf16::EditorSelection};
use codemirror_view::bidi::{
    BidiIsolate, BidiSpan, Direction, bidi_spans, bidi_spans_utf16, move_visually_utf16,
};

use Direction::{Ltr, Rtl};

fn direction(field: &str) -> Direction {
    match field {
        "0" => Ltr,
        "1" => Rtl,
        _ => panic!("invalid direction: {field}"),
    }
}

fn isolates(
    records: &mut Peekable<impl Iterator<Item = (usize, BidiIsolate)>>,
    depth: usize,
) -> Vec<BidiIsolate> {
    let mut result = Vec::new();
    while records.peek().is_some_and(|&(level, _)| level == depth) {
        let (_, mut isolate) = records.next().unwrap();
        isolate.inner = isolates(records, depth + 1);
        result.push(isolate);
    }
    result
}

fn fields<const N: usize>(row: &str, separator: char) -> [&str; N] {
    row.split(separator).collect::<Vec<_>>().try_into().unwrap()
}

fn units(field: &str) -> Vec<u16> {
    if field == "-" {
        return Vec::new();
    }
    field
        .split_whitespace()
        .map(|u| u16::from_str_radix(u, 16).unwrap())
        .collect()
}

fn assoc(field: &str) -> Option<Assoc> {
    match field {
        "-1" => Some(Assoc::Before),
        "0" => None,
        "1" => Some(Assoc::After),
        _ => panic!("invalid association: {field}"),
    }
}

fn level(field: &str) -> Option<u8> {
    (field != "-").then(|| field.parse().unwrap())
}

fn check_motion(id: &str, dir: Direction, line: &[u16], order: &[BidiSpan]) {
    for row in include_str!("fixtures/utf16_bidi_motion.tsv").lines() {
        let (name, step) = row.split_once('\t').unwrap();
        if name != id {
            continue;
        }
        let [pos, side, bidi, forward, result, crossed] = fields(step, '\t');
        let from = 13;
        let start = EditorSelection::cursor(
            from + pos.parse::<usize>().unwrap(),
            assoc(side),
            level(bidi),
            None,
        );
        let actual = move_visually_utf16(line, from, order, dir, start, forward == "1");
        if result == "-" {
            assert!(actual.is_none(), "{row}: {actual:?}");
        } else {
            let actual = actual.unwrap_or_else(|| panic!("{row}: no motion"));
            let [head, side, bidi] = fields(result, ':');
            let cursor =
                EditorSelection::cursor(head.parse().unwrap(), assoc(side), level(bidi), None);
            assert_eq!(actual.selection, cursor, "{row}");
            assert_eq!(actual.moved_over, units(crossed), "{row}");
        }
    }
}

fn span(from: usize, to: usize, level: usize) -> BidiSpan {
    BidiSpan { from, to, level }
}

fn isolate(from: usize, to: usize, direction: Option<Direction>) -> BidiIsolate {
    BidiIsolate {
        from,
        to,
        direction,
        inner: Vec::new(),
    }
}

// Only compare the byte API where both the input and the requested endpoints
// are representable in UTF-8. A split surrogate must never round to a byte edge.
fn to_bytes(tree: &[BidiIsolate], offsets: &[Option<usize>]) -> Option<Vec<BidiIsolate>> {
    tree.iter()
        .map(|iso| {
            Some(BidiIsolate {
                from: offsets[iso.from]?,
                to: offsets[iso.to]?,
                direction: iso.direction,
                inner: to_bytes(&iso.inner, offsets)?,
            })
        })
        .collect()
}

#[test]
fn span_order_matches_pinned_compute_order() {
    let mut failures = Vec::new();
    for row in include_str!("fixtures/utf16_bidi.tsv").lines() {
        let [id, dir, text, tree, order] = fields(row, '\t');
        let dir = direction(dir);
        let units = units(text);
        let mut records = tree
            .split_whitespace()
            .map(|record| {
                let [depth, from, to, dir] = fields(record, ':');
                (
                    depth.parse().unwrap(),
                    isolate(
                        from.parse().unwrap(),
                        to.parse().unwrap(),
                        (dir != "-").then(|| direction(dir)),
                    ),
                )
            })
            .peekable();
        let tree = isolates(&mut records, 0);
        assert!(records.next().is_none(), "{id}");
        let expected: Vec<_> = order
            .split_whitespace()
            .map(|run| {
                let [from, to, level] = fields(run, ':');
                span(
                    from.parse().unwrap(),
                    to.parse().unwrap(),
                    level.parse().unwrap(),
                )
            })
            .collect();
        let actual = bidi_spans_utf16(&units, dir, &tree);
        if actual.as_ref() != Ok(&expected) {
            failures.push(format!("{id}: got {actual:?}, expected {expected:?}"));
        } else {
            check_motion(id, dir, &units, &expected);
        }

        if let Ok(text) = String::from_utf16(&units) {
            let mut offsets = vec![None; units.len() + 1];
            let mut unit = 0;
            for (byte, ch) in text.char_indices() {
                offsets[unit] = Some(byte);
                unit += ch.len_utf16();
            }
            offsets[unit] = Some(text.len());
            if let Some(tree) = to_bytes(&tree, &offsets) {
                let byte_order: Vec<_> = expected
                    .iter()
                    .map(|run| {
                        span(
                            offsets[run.from].unwrap(),
                            offsets[run.to].unwrap(),
                            run.level,
                        )
                    })
                    .collect();
                assert_eq!(
                    bidi_spans(&text, dir, &tree),
                    Ok(byte_order),
                    "byte order: {id}"
                );
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn byte_order_keeps_its_neutral_resolution_at_adjacent_isolates() {
    let tree = [isolate(3, 4, Some(Ltr)), isolate(4, 5, Some(Ltr))];
    assert_eq!(
        bidi_spans("א.xy1", Ltr, &tree),
        Ok(vec![
            span(5, 6, 2),
            span(4, 5, 2),
            span(3, 4, 2),
            span(0, 3, 1)
        ])
    );
}

#[test]
fn isolate_validation_uses_unit_offsets_and_bounds_nesting() {
    let units: Vec<_> = "a😀א".encode_utf16().collect();
    let rtl = |from, to| isolate(from, to, Some(Rtl));
    for tree in [
        vec![rtl(1, 1)],
        vec![rtl(3, 2)],
        vec![rtl(2, 5)],
        vec![rtl(2, 4), rtl(1, 2)],
        vec![rtl(1, 3), rtl(2, 4)],
        vec![BidiIsolate {
            inner: vec![rtl(1, 3)],
            ..rtl(2, 4)
        }],
        vec![BidiIsolate {
            inner: vec![rtl(2, 4)],
            ..rtl(1, 3)
        }],
    ] {
        assert_eq!(
            bidi_spans_utf16(&units, Ltr, &tree),
            Err(EditError::InvalidRange),
            "{tree:?}"
        );
    }
    assert_eq!(
        bidi_spans_utf16(&[], Rtl, &[rtl(0, 1)]),
        Err(EditError::InvalidRange)
    );
    assert_eq!(
        bidi_spans("a😀א", Ltr, &[rtl(2, 5)]),
        Err(EditError::InvalidRange)
    );

    let mut tree = Vec::new();
    for _ in 0..64 {
        tree = vec![BidiIsolate {
            inner: tree,
            ..rtl(2, 3)
        }];
    }
    assert!(bidi_spans_utf16(&units, Ltr, &tree).is_ok());
    let tree = [BidiIsolate {
        inner: tree,
        ..rtl(2, 3)
    }];
    assert_eq!(
        bidi_spans_utf16(&units, Ltr, &tree),
        Err(EditError::InvalidRange)
    );
}

#[test]
fn cutoff_counts_code_units_before_inspecting_isolates() {
    let mut line: Vec<_> = "😀"
        .repeat(2047)
        .encode_utf16()
        .chain("אב".encode_utf16())
        .collect();
    let bad = [isolate(0, usize::MAX, Some(Rtl))];
    assert_eq!(
        bidi_spans_utf16(&line, Rtl, &[]),
        Ok(vec![span(0, 4094, 2), span(4094, 4096, 1)])
    );
    assert_eq!(
        bidi_spans_utf16(&line, Rtl, &bad),
        Err(EditError::InvalidRange)
    );
    line.push(0x05d2);
    assert_eq!(
        bidi_spans_utf16(&line, Rtl, &bad),
        Ok(vec![span(0, 4097, 0)])
    );
}
