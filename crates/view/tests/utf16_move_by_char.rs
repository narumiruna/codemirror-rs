use codemirror_state::{
    Assoc, EditError,
    utf16::{EditorSelection, SelectionRange, Text},
};
use codemirror_view::bidi::{BidiIsolate, Direction, bidi_spans_utf16, move_by_char_utf16};

fn fields<const N: usize>(row: &str, separator: char) -> [&str; N] {
    row.split(separator).collect::<Vec<_>>().try_into().unwrap()
}

fn units(field: &str) -> Vec<u16> {
    field
        .split_whitespace()
        .map(|unit| u16::from_str_radix(unit, 16).unwrap())
        .collect()
}

fn direction(field: &str) -> Direction {
    match field {
        "0" => Direction::Ltr,
        "1" => Direction::Rtl,
        _ => panic!("invalid direction: {field}"),
    }
}

fn selection(field: &str) -> SelectionRange {
    let [head, assoc, level, goal, anchor] = fields(field, ':');
    let assoc = match assoc {
        "-1" => Some(Assoc::Before),
        "0" => None,
        "1" => Some(Assoc::After),
        _ => panic!("invalid association: {assoc}"),
    };
    EditorSelection::range(
        anchor.parse().unwrap(),
        head.parse().unwrap(),
        (goal != "-").then(|| goal.parse().unwrap()),
        (level != "-").then(|| level.parse().unwrap()),
        assoc,
    )
}

#[test]
fn supplied_line_walk_matches_pinned_view() {
    for row in include_str!("fixtures/utf16_move_by_char.tsv").lines() {
        let [id, lines, start, forward, answers, result, visits, crossed] = fields(row, '\t');
        let lines: Vec<_> = lines
            .split(';')
            .map(|line| {
                let [dir, text, isolates] = fields(line, ':');
                let isolates: Vec<_> = isolates
                    .split_whitespace()
                    .map(|isolate| {
                        let [from, to, dir] = fields(isolate, ',');
                        BidiIsolate {
                            from: from.parse().unwrap(),
                            to: to.parse().unwrap(),
                            direction: Some(direction(dir)),
                            inner: Vec::new(),
                        }
                    })
                    .collect();
                (direction(dir), units(text), isolates)
            })
            .collect();
        let stored_lines: Vec<_> = lines.iter().map(|(_, text, _)| text.as_slice()).collect();
        let doc = Text::from_lines(&stored_lines).unwrap();
        let expected_clusters: Vec<_> = if crossed == "-" {
            Vec::new()
        } else {
            crossed.split('|').map(units).collect()
        };
        let mut visited = Vec::new();
        let mut crossed = Vec::new();
        let mut accept = |cluster: &[u16]| {
            // Fail instead of hanging if the cyclic walk stops being checked.
            assert!(crossed.len() < expected_clusters.len(), "{id}: extra step");
            let answer = answers.as_bytes()[crossed.len().min(answers.len() - 1)];
            crossed.push(cluster.to_vec());
            answer == b'1'
        };
        let target = move_by_char_utf16(
            &doc,
            selection(start),
            forward == "1",
            |line, units| {
                visited.push(line.number);
                let (dir, text, isolates) = &lines[line.number - 1];
                assert_eq!(units, text, "{id}");
                Ok((*dir, bidi_spans_utf16(units, *dir, isolates)?))
            },
            (answers != "-").then_some(&mut accept),
        );
        let expected = if result == "cycle" {
            Err(EditError::InvalidRange)
        } else {
            Ok(selection(result))
        };
        assert_eq!(target, expected, "{id}");
        assert_eq!(crossed, expected_clusters, "{id}");
        assert_eq!(
            visited,
            visits
                .split_whitespace()
                .map(|n| n.parse().unwrap())
                .collect::<Vec<usize>>(),
            "{id}"
        );
    }
}

#[test]
fn rejects_invalid_head_and_propagates_line_order_errors() {
    let doc = Text::from_lines(&[&[b'a'.into()], &[]]).unwrap();
    let start = EditorSelection::cursor(doc.len() + 1, None, None, None);
    assert_eq!(
        move_by_char_utf16(&doc, start, true, |_, _| panic!("no line lookup"), None),
        Err(EditError::InvalidSelection)
    );

    let start = EditorSelection::cursor(0, None, None, None);
    let mut calls = 0;
    let result = move_by_char_utf16(
        &doc,
        start,
        true,
        |line, units| {
            let dir = Direction::Ltr;
            if line.number == 2 {
                return Err(EditError::InvalidRange);
            }
            Ok((dir, bidi_spans_utf16(units, dir, &[])?))
        },
        Some(&mut |cluster| {
            // Looking up the next line fails before the predicate sees LF.
            assert_eq!(cluster, &[u16::from(b'a')]);
            calls += 1;
            false
        }),
    );
    assert_eq!(result, Err(EditError::InvalidRange));
    assert_eq!(calls, 1);
}
