use codemirror_languages::language::markdown::{
    MarkdownConfig, MarkdownDialect, MarkdownDocument, MarkdownNode, MarkdownOverlay,
    MarkdownUnitConfig, MarkdownUnitNode, markdown_syntax_utf16, markdown_utf16_configured,
};
use codemirror_state::{Text, utf16};
use serde_json::Value;

const REPLAY: &str = include_str!("fixtures/markdown_block_html_whitespace.jsonl");

type Row = (usize, String, usize, usize);
type Overlay = (String, usize, usize, Vec<[usize; 2]>);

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

#[test]
fn block_html_matches_pinned_trees_and_overlay_ranges() {
    for line in REPLAY.lines().skip(1) {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = &row["name"];
        let stored: Vec<String> = serde_json::from_value(row["lines"].clone()).unwrap();
        let lines: Vec<_> = stored.iter().map(String::as_str).collect();
        let dialect = if row["extended"].as_bool().unwrap() {
            MarkdownDialect::Extended
        } else {
            MarkdownDialect::CommonMark
        };
        let expected: Vec<Row> = serde_json::from_value(row["nodes"].clone()).unwrap();
        let overlays: Vec<Overlay> = serde_json::from_value(row["overlays"].clone()).unwrap();
        let units: Vec<Vec<u16>> = lines
            .iter()
            .map(|line| line.encode_utf16().collect())
            .collect();
        let text =
            utf16::Text::from_lines(&units.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = utf16::EditorState::new_with_extensions(
            utf16::TextInput::Text(&text),
            utf16::EditorSelection::single(0, 0),
            markdown_utf16_configured(MarkdownConfig::default(), MarkdownUnitConfig::new(dialect)),
        )
        .unwrap();
        let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
        let mut rows = Vec::new();
        unit_rows(syntax.root(), 0, &mut rows);
        assert_eq!(rows, expected, "{name}: UTF-16 tree");
        let regions: Vec<_> = syntax
            .html_overlays()
            .unwrap()
            .iter()
            .map(|html| {
                let range = html.host_range();
                let segments: Vec<_> = html
                    .included_ranges()
                    .iter()
                    .map(|r| [r.start, r.end])
                    .collect();
                (
                    html.host_kind().name().to_owned(),
                    range.start,
                    range.end,
                    segments,
                )
            })
            .collect();
        assert_eq!(regions, overlays, "{name}: UTF-16 overlays");

        let text = Text::from_lines(&lines);
        let mut bytes = Vec::new();
        for (at, ch) in text.as_str().char_indices() {
            bytes.push(Some(at));
            if ch.len_utf16() == 2 {
                bytes.push(None);
            }
        }
        bytes.push(Some(text.len()));
        let byte = |at: usize| bytes[at].expect("pinned range splits a scalar");
        let doc = MarkdownDocument::parse_with_dialect(text, dialect);
        rows.clear();
        byte_rows(doc.root(), 0, &mut rows);
        let expected: Vec<_> = expected
            .into_iter()
            .map(|(depth, kind, from, to)| (depth, kind, byte(from), byte(to)))
            .collect();
        assert_eq!(rows, expected, "{name}: original byte tree");
        let regions: Vec<_> = doc
            .overlays()
            .filter_map(|overlay| match overlay {
                MarkdownOverlay::Html { ranges } => Some(ranges),
                _ => None,
            })
            .collect();
        let expected: Vec<Vec<_>> = overlays
            .into_iter()
            .map(|(_, _, _, ranges)| {
                ranges
                    .into_iter()
                    .map(|[from, to]| byte(from)..byte(to))
                    .collect()
            })
            .collect();
        assert_eq!(regions, expected, "{name}: original byte overlays");
    }
}

#[test]
fn block_html_replay_uses_repository_pins() {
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
