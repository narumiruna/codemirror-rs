use std::io::{BufRead, BufReader};

use codemirror_rs::{
    language::{
        cpp::cpp_syntax_utf16,
        lezer::{ParseError, SyntaxTree},
    },
    language_data::cpp_language,
    utf16::{Change, ChangeSet, EditorSelection, EditorState, TextInput},
};

type Row = [usize; 5];
type Snapshot = (Option<usize>, Vec<Row>);

fn rows(tree: &SyntaxTree) -> impl Iterator<Item = Row> {
    let mut stack = vec![(0, tree.root())];
    std::iter::from_fn(move || {
        let (depth, node) = stack.pop()?;
        stack.extend(node.children().rev().map(|n| (depth + 1, n)));
        let r = node.range();
        Some([
            depth,
            usize::from(node.term()),
            r.start,
            r.end,
            usize::from(node.is_packed()),
        ])
    })
}

fn check_parsers(doc: &str, error: Option<usize>, check: impl Fn(&SyntaxTree)) {
    assert!(doc.is_ascii());
    let units: Vec<_> = doc.encode_utf16().collect();
    let cpp = cpp_language();
    let strict = cpp.configure(Some(true), None);
    for result in [strict.parse(doc), strict.parse_utf16(&units)] {
        assert_eq!(
            match result {
                Ok(_) => None,
                Err(ParseError::UnexpectedToken { offset, .. }) => Some(offset),
                Err(e) => panic!("strict parse: {e}"),
            },
            error
        );
    }
    check(&cpp.parse(doc).unwrap());
    check(&cpp.parse_utf16(&units).unwrap());
}

#[test]
fn nested_template_forks_and_large_left_associative_reductions() {
    type Case = (String, String, usize, String, Option<usize>, usize, u32);
    let fixture = include_str!("fixtures/cpp_header_reductions.jsonl");
    assert_eq!(fixture.lines().count(), 2, "expected both reduced cases");
    for line in fixture.lines() {
        let (prefix, part, n, suffix, error, count, hash): Case =
            serde_json::from_str(line).unwrap();
        check_parsers(&(prefix + &part.repeat(n) + &suffix), error, |tree| {
            let (n, digest) = rows(tree).fold((0, 2166136261u32), |(count, h), row| {
                (
                    count + 1,
                    row.iter()
                        .fold(h, |h, &w| (h ^ w as u32).wrapping_mul(16777619)),
                )
            });
            assert_eq!((n, digest), (count, hash));
        });
    }
}

fn check_rows(case: &str, tree: &SyntaxTree, expected: &[Row]) {
    let mut it = rows(tree);
    for (i, row) in expected.iter().enumerate() {
        assert_eq!(it.next().as_ref(), Some(row), "{case}: row {i}");
    }
    assert!(it.next().is_none(), "{case}: extra rows");
}

#[test]
#[ignore = "generate CPP_HEADER_ORACLE with cpp_headers.mjs and the pinned Ubuntu headers"]
fn full_truncated_and_edited_ubuntu_headers() {
    type Header = (String, String, usize, String, [Snapshot; 3]);
    let path =
        std::env::var_os("CPP_HEADER_ORACLE").expect("set CPP_HEADER_ORACLE to the JSONL capture");
    let file = std::fs::File::open(path).expect("open CPP_HEADER_ORACLE");
    let mut names = std::collections::BTreeSet::new();
    for line in BufReader::new(file).lines() {
        let (name, doc, cut, insert, snapshots): Header =
            serde_json::from_str(&line.unwrap()).unwrap();
        let edited = format!("{}{}{}", &doc[..cut], insert, &doc[cut..]);
        for (text, (err, expected)) in [doc.as_str(), &doc[..cut], &edited]
            .into_iter()
            .zip(&snapshots)
        {
            check_parsers(text, *err, |tree| check_rows(&name, tree, expected));
        }
        let units: Vec<_> = doc.encode_utf16().collect();
        let old = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            cpp_language().utf16_extension(),
        )
        .unwrap();
        let change = ChangeSet::of(
            old.text().len(),
            [Change::new(
                cut..cut,
                old.to_text(&insert.encode_utf16().collect::<Vec<_>>())
                    .unwrap(),
            )],
        )
        .unwrap();
        let state = old.update(&change, None).unwrap().state;
        for (state, (_, expected)) in [(&state, &snapshots[2]), (&old, &snapshots[0])] {
            check_rows(
                &name,
                cpp_syntax_utf16(state).unwrap().unwrap().tree(),
                expected,
            );
        }
        assert!(names.insert(name), "duplicate header in CPP_HEADER_ORACLE");
    }
    assert_eq!(names.len(), 9);
}
