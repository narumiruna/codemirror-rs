use std::ops::Range;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Text, Transaction,
    language::{cpp::CppDocument, fold::foldable_in_state, go::GoDocument},
    language_data::{cpp_language, go_language},
    view::EditorView,
};
use serde_json::Value;

fn byte_range(wire: &Value) -> Option<Range<usize>> {
    let at = |index: usize| usize::try_from(wire[index].as_u64()?).ok();
    Some(at(0)?..at(1)?)
}

fn check(
    source: &str,
    lines: &Text,
    comments: impl Iterator<Item = (Range<usize>, Option<Range<usize>>)>,
    foldable: impl Fn(usize, usize) -> Option<Range<usize>>,
    expected: &Value,
) {
    let expected_comments = expected["comments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (byte_range(&row[0]).unwrap(), byte_range(&row[1])));
    assert!(
        comments.eq(expected_comments),
        "comment fold for {source:?}: {expected}"
    );
    let rows = expected["lines"].as_array().unwrap();
    assert_eq!(lines.line_count(), rows.len(), "{source:?}");
    for (index, row) in rows.iter().enumerate() {
        let line = lines.line(index + 1).unwrap();
        assert_eq!(Some(line.range.clone()), byte_range(&row[0]), "{source:?}");
        assert_eq!(
            foldable(line.range.start, line.range.end),
            byte_range(&row[1]),
            "{source:?} line {}",
            index + 1
        );
    }
}

#[test]
fn published_cpp_and_go_comments_match_pinned_fold_ranges() {
    for raw in include_str!("fixtures/c_go_comment_folds.jsonl").lines() {
        let row: Value = serde_json::from_str(raw).unwrap();
        let extension = match row["language"].as_str().unwrap() {
            "Cpp" => cpp_language().viewport_extension(),
            "Go" => go_language().viewport_extension(),
            name => panic!("unknown language {name}"),
        };
        let source = row["source"].as_str().unwrap();
        let state = EditorState::with_extensions(source, extension).unwrap();
        let mut view = EditorView::<()>::new(state);
        let check = |state: &EditorState, expected: &Value| {
            for line in expected["lines"].as_array().unwrap() {
                let range = byte_range(&line[0]).unwrap();
                assert_eq!(
                    foldable_in_state(state, range.start, range.end),
                    byte_range(&line[1]),
                    "{source:?}: {range:?}"
                );
            }
        };
        let original = view.state().clone();
        check(view.state(), &row);
        if let Some(deleted) = row.get("deleted") {
            let end = source.len() - 2;
            for (range, text, expected) in [
                (end..source.len(), "", deleted),
                (end..end, "*/", &row["repaired"]),
            ] {
                let edit = ChangeSet::single(Change::new(range, text)).unwrap();
                view.update(Transaction::new(edit), (), |_| (None, ()))
                    .unwrap();
                check(view.state(), expected);
            }
        }
        check(&original, &row);
    }
}

#[test]
fn comment_folds_match_pinned_editor_units_at_valid_byte_boundaries() {
    macro_rules! replay {
        ($kind:ty, $source:expr, $expected:expr) => {{
            let verify = |doc: &$kind, expected: &Value| {
                check(
                    doc.text().as_str(),
                    doc.syntax_lines(),
                    doc.nodes()
                        .filter(|node| node.kind().name() == "BlockComment")
                        .map(|node| (node.range(), node.fold_range())),
                    |from, to| doc.foldable(from, to),
                    expected,
                );
            };
            let source = $source;
            let doc = <$kind>::parse(Text::new(source));
            verify(&doc, &$expected);
            if let Some(expected) = $expected.get("deleted") {
                let end = source.len() - 2;
                let edited = doc
                    .reparse(&ChangeSet::single(Change::new(end..source.len(), "")).unwrap())
                    .unwrap();
                assert_eq!(edited.text().as_str(), &source[..end]);
                verify(&edited, expected);
                let repaired = edited
                    .reparse(&ChangeSet::single(Change::new(end..end, "*/")).unwrap())
                    .unwrap();
                assert_eq!(repaired.text().as_str(), source);
                verify(&repaired, &$expected["repaired"]);
            }
        }};
    }

    for row in include_str!("fixtures/c_go_comment_folds.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let source = case["source"].as_str().unwrap();
        match case["language"].as_str().unwrap() {
            "Cpp" => replay!(CppDocument, source, case),
            "Go" => replay!(GoDocument, source, case),
            name => panic!("unknown language {name}"),
        }
    }
}
