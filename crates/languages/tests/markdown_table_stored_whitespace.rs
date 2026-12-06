use codemirror_languages::language::markdown::{
    MarkdownDialect, MarkdownDocument, MarkdownNode, MarkdownSyntaxSource, MarkdownUnitNode,
    MarkdownUnitSyntax,
};
use codemirror_state::{Change, ChangeSet, Text, utf16};
use serde_json::Value;

const REPLAY: &str = include_str!("fixtures/markdown_table_stored_whitespace.jsonl");

type Row = (usize, String, usize, usize);

fn byte_text(lines: &[String]) -> Text {
    Text::from_lines(&lines.iter().map(String::as_str).collect::<Vec<_>>())
}

fn unit_text(lines: &[String]) -> utf16::Text {
    let units: Vec<Vec<u16>> = lines
        .iter()
        .map(|line| line.encode_utf16().collect())
        .collect();
    utf16::Text::from_lines(&units.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn byte_rows(node: &MarkdownNode, depth: usize, rows: &mut Vec<Row>) {
    let range = node.range();
    rows.push((depth, node.kind().name().into(), range.start, range.end));
    for child in node.children() {
        byte_rows(child, depth + 1, rows);
    }
}

fn unit_rows(node: MarkdownUnitNode<'_>, depth: usize, rows: &mut Vec<Row>) {
    let range = node.range();
    rows.push((depth, node.kind().name().into(), range.start, range.end));
    for child in node.children() {
        unit_rows(child, depth + 1, rows);
    }
}

fn check_bytes(doc: &MarkdownDocument, expected: &[Row], label: &str) {
    let source = doc.text().as_str();
    let mut map = vec![None; source.encode_utf16().count() + 1];
    let mut unit = 0;
    for (byte, ch) in source.char_indices() {
        map[unit] = Some(byte);
        unit += ch.len_utf16();
    }
    map[unit] = Some(source.len());
    let expected: Vec<_> = expected
        .iter()
        .map(|(depth, kind, from, to)| {
            (*depth, kind.clone(), map[*from].unwrap(), map[*to].unwrap())
        })
        .collect();
    let mut actual = Vec::new();
    byte_rows(doc.root(), 0, &mut actual);
    assert_eq!(actual, expected, "{label}: UTF-8 tree");
}

fn check_units(doc: &utf16::Text, dialect: MarkdownDialect, expected: &[Row], label: &str) {
    let parsed =
        MarkdownUnitSyntax::parse_with_dialect(MarkdownSyntaxSource::Stored(doc.clone()), dialect)
            .unwrap_or_else(|| panic!("{label}: rejected UTF-16 input"));
    let mut actual = Vec::new();
    unit_rows(parsed.root(), 0, &mut actual);
    assert_eq!(actual, expected, "{label}: UTF-16 tree");
}

#[test]
fn table_whitespace_replays_pinned_stored_lines() {
    for line in REPLAY.lines().skip(1) {
        let mut case: Value = serde_json::from_str(line).unwrap();
        let dialect = match case["dialect"].as_str().unwrap() {
            "extended" => MarkdownDialect::Extended,
            "commonmark" => MarkdownDialect::CommonMark,
            other => panic!("unknown dialect {other}"),
        };
        let lines: Vec<String> = serde_json::from_value(case["lines"].take()).unwrap();
        let nodes: Vec<Row> = serde_json::from_value(case["nodes"].take()).unwrap();
        let steps: Vec<Value> = serde_json::from_value(case["steps"].take()).unwrap();
        let name = case["name"].as_str().unwrap();
        let mut doc = MarkdownDocument::parse_with_dialect(byte_text(&lines), dialect);
        let mut units = unit_text(&lines);
        check_units(&units, dialect, &nodes, name);
        check_bytes(&doc, &nodes, name);
        for mut step in steps {
            let line: usize = serde_json::from_value(step["line"].take()).unwrap();
            let insert: Vec<String> = serde_json::from_value(step["insert"].take()).unwrap();
            let nodes: Vec<Row> = serde_json::from_value(step["nodes"].take()).unwrap();
            let previous = doc.text().as_str().to_owned();
            let edited = doc.text().line(line).unwrap().range;
            let changes = ChangeSet::single(Change::from_text(edited, byte_text(&insert))).unwrap();
            doc = doc.reparse(&changes).unwrap();
            assert_eq!(doc.text().as_str(), previous, "{name}");
            let edited = units.line(line).unwrap().range;
            units = units.replace(edited, &unit_text(&insert)).unwrap();
            assert_eq!(doc.text().line_count(), units.line_count(), "{name}");
            check_units(&units, dialect, &nodes, name);
            check_bytes(&doc, &nodes, name);
            let cold = MarkdownDocument::parse_with_dialect(doc.text().clone(), dialect);
            assert_eq!(doc.root(), cold.root(), "{name}: reparse");
        }
    }
}

#[test]
fn replay_records_the_repository_pins() {
    let header: Value = serde_json::from_str(REPLAY.lines().next().unwrap()).unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in [
        "@codemirror/lang-markdown",
        "@lezer/markdown",
        "@codemirror/state",
    ] {
        assert!(packages.iter().any(|pin| pin["name"] == name), "{name}");
    }
    for pin in packages {
        let expected = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|key| manifest[key].as_array().unwrap())
            .find(|expected| pin["name"] == expected["name"])
            .unwrap();
        for key in ["version", "integrity", "commit"] {
            assert_eq!(pin[key], expected[key], "{} {key}", pin["name"]);
        }
    }
}
