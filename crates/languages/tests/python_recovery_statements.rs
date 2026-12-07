use codemirror_languages::language::{IndentOptions, StreamSettings, python::PythonDocument};
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn snapshot(doc: &PythonDocument) -> Value {
    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| {
            let r = node.range();
            let depth = std::iter::successors(node.parent(), |n| n.parent()).count();
            json!([depth, node.name(), r.start, r.end])
        })
        .collect();
    let settings = StreamSettings {
        indent_unit: 4,
        ..Default::default()
    };
    let lines: Vec<_> = (1..=doc.text().line_count())
        .map(|i| {
            let line = doc.text().line(i).unwrap().range;
            let indent = doc.indentation(line.start, settings, IndentOptions::default());
            let fold = doc.foldable(line.start, line.end).map(|r| [r.start, r.end]);
            json!([line.start, line.end, indent, fold])
        })
        .collect();
    json!({"nodes": nodes, "lines": lines})
}

#[test]
fn incomplete_statements_retain_pinned_syntax_indentation_and_folds() {
    let mut failures = Vec::new();
    for line in include_str!("fixtures/python_recovery_statements.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source = row["source"].as_str().unwrap();
        let first = source.find('\n').map_or(0, |i| i + 1);
        let before = PythonDocument::parse(Text::new(&source[..first]));
        let insert = ChangeSet::single(Change::new(first..first, &source[first..])).unwrap();
        let changed = before.reparse(&insert).unwrap();
        let fresh = PythonDocument::parse(Text::new(source));
        let remove = ChangeSet::single(Change::new(first..source.len(), "")).unwrap();
        let restored = changed.reparse(&remove).unwrap();
        for (path, doc, expected) in [
            ("edited", &changed, &row["after"]),
            ("fresh", &fresh, &row["after"]),
            ("initial", &before, &row["before"]),
            ("restored", &restored, &row["before"]),
        ] {
            let actual = snapshot(doc);
            if let Some(key) = ["nodes", "lines"]
                .into_iter()
                .find(|&k| actual[k] != expected[k])
            {
                let actual = actual[key].as_array().unwrap();
                let expected = expected[key].as_array().unwrap();
                let i = actual
                    .iter()
                    .zip(expected)
                    .take_while(|(a, b)| a == b)
                    .count();
                failures.push(format!(
                    "{path} {source:?} {key}[{i}] expected {:?}, got {:?}",
                    expected.get(i).map(Value::to_string),
                    actual.get(i).map(Value::to_string)
                ));
                break;
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
