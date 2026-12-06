use codemirror_languages::language::{
    lezer::{ParseError, SyntaxTree},
    python::{PythonDocument, parse_raw_utf16},
};
use codemirror_state::Text;
use serde_json::{Value, json};

#[test]
fn raw_python_matches_the_pinned_unit_trees_and_strict_offsets() {
    for line in include_str!("fixtures/python_raw_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        for (strict, key) in [(true, "strict"), (false, "recovering")] {
            let actual = snapshot(parse_raw_utf16(&units, strict));
            assert_eq!(actual, row[key], "{} ({key})", row["name"]);
        }
    }
}

#[test]
fn raw_input_size_limit_counts_units() {
    let oversized = vec![u16::from(b' '); (1 << 20) + 1];
    for strict in [true, false] {
        assert!(matches!(
            parse_raw_utf16(&oversized, strict),
            Err(ParseError::LimitExceeded { offset: 0 })
        ));
    }
}

#[test]
fn deep_context_retains_the_shared_stack_limit() {
    let nested = |depth| {
        format!("a = {}\"😀\"{}\n", "[".repeat(depth), "]".repeat(depth))
            .encode_utf16()
            .collect::<Vec<_>>()
    };
    let within_limit = nested(2790);
    let over_limit = nested(3200);
    let complete = parse_raw_utf16(&within_limit, true).unwrap();
    assert_eq!(complete.root().range(), 0..within_limit.len());
    assert!(matches!(
        parse_raw_utf16(&over_limit, true),
        Err(ParseError::UnexpectedToken { offset: 2802, .. })
    ));
    let recovered = parse_raw_utf16(&over_limit, false).unwrap();
    let mut pending = vec![recovered.root()];
    let has_error = std::iter::from_fn(|| {
        let node = pending.pop()?;
        pending.extend(node.children());
        Some(node)
    })
    .any(|node| node.is_error());
    assert!(has_error);
}

#[test]
fn byte_document_keeps_escape_scalar_boundaries_and_limits() {
    let doc = PythonDocument::parse(Text::new("s = '\\😀'\r\n"));
    assert!(!doc.is_recovered());
    assert_eq!(
        doc.nodes()
            .find(|node| node.name() == "Escape")
            .unwrap()
            .range(),
        5..10
    );
    assert!(doc.nodes().all(|node| {
        let range = node.range();
        doc.text().as_str().is_char_boundary(range.start)
            && doc.text().as_str().is_char_boundary(range.end)
    }));

    // Keep the byte repair gate below the full parse cap.
    let malformed = |padding| format!("#{}\nx =\ny = 1\n", "a".repeat(padding));
    let repaired = PythonDocument::parse(Text::new(malformed(0)));
    let above_repair_cap = PythonDocument::parse(Text::new(malformed(1 << 16)));
    assert!(repaired.is_recovered() && above_repair_cap.is_recovered());
    assert_eq!(
        repaired
            .nodes()
            .filter(|node| node.name() == "AssignStatement")
            .count(),
        2
    );
    assert_eq!(above_repair_cap.nodes().count(), 2); // Script and fallback error.

    let oversized = format!("#{}\n", "😀".repeat(1 << 18));
    let doc = PythonDocument::parse(Text::new(&oversized));
    assert!(doc.is_recovered());
    assert_eq!(doc.root().range(), 0..oversized.len());
    assert_eq!(doc.nodes().count(), 2);
}

fn snapshot(parsed: Result<SyntaxTree, ParseError>) -> Value {
    match parsed {
        Ok(tree) => {
            assert!(tree.configured_node_types().is_none());
            assert!(!tree.has_incremental_state());
            let mut pending = vec![(0, tree.root())];
            let mut nodes = Vec::new();
            while let Some((depth, node)) = pending.pop() {
                let range = node.range();
                nodes.push(json!([
                    depth,
                    node.term(),
                    node.name(),
                    range.start,
                    range.end,
                    node.is_error()
                ]));
                pending.extend(node.children().rev().map(|child| (depth + 1, child)));
            }
            json!({"nodes": nodes})
        }
        Err(ParseError::UnexpectedToken { offset, .. }) => json!({"offset": offset}),
        Err(error) => json!({"error": error.to_string()}),
    }
}
