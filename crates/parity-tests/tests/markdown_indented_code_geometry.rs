use codemirror_rs::{
    Assoc,
    language::markdown::{
        MarkdownDialect, MarkdownUnitCodeConfig, MarkdownUnitCodeParser, MarkdownUnitConfig,
        MarkdownUnitNode, markdown_syntax_utf16, markdown_utf16_configured,
    },
    language_data::xml_language,
    utf16::{EditorSelection, EditorState, Text, TextInput},
};
use serde_json::{Value, json};

fn nodes(node: MarkdownUnitNode<'_>, depth: usize, rows: &mut Vec<Value>) {
    let range = node.range();
    rows.push(json!([depth, node.kind().name(), range.start, range.end]));
    for child in node.children() {
        nodes(child, depth + 1, rows);
    }
}

#[test]
fn pinned_lossless_indented_code_geometry() {
    let mut rows = include_str!("fixtures/markdown_indented_code_geometry.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in [
        "@codemirror/lang-markdown",
        "@lezer/markdown",
        "@codemirror/lang-xml",
        "@lezer/xml",
    ] {
        let captured = packages.iter().find(|pin| pin["name"] == name).unwrap();
        let pinned = ["packages", "referenceDependencies"]
            .into_iter()
            .flat_map(|key| manifest[key].as_array().unwrap())
            .find(|pin| pin["name"] == name)
            .unwrap();
        for key in ["version", "integrity", "commit"] {
            assert_eq!(captured[key], pinned[key], "{name}: {key}");
        }
    }

    for row in rows {
        let name = &row["name"];
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let xml = xml_language();
        let dialect = if row["extended"] == true {
            MarkdownDialect::Extended
        } else {
            MarkdownDialect::CommonMark
        };
        let config = MarkdownUnitConfig::new(dialect).with_code_languages(MarkdownUnitCodeConfig {
            default_code_language: Some(MarkdownUnitCodeParser::Xml(xml.clone())),
            ..Default::default()
        });
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            markdown_utf16_configured(Default::default(), config),
        )
        .unwrap();
        let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
        let mut outer = Vec::new();
        nodes(syntax.root(), 0, &mut outer);
        let mounts: Vec<_> = syntax
            .code_overlays()
            .iter()
            .map(|mount| {
                let host = mount.host_range();
                let root = mount.root_in_source();
                let ranges: Vec<_> = mount
                    .included_ranges()
                    .iter()
                    .map(|range| [range.start, range.end])
                    .collect();
                json!([
                    mount.host_kind().name(),
                    host.start,
                    host.end,
                    root.name(),
                    root.range().len(),
                    ranges
                ])
            })
            .collect();
        let regions: Vec<_> = xml
            .find_regions_utf16(&state)
            .unwrap()
            .into_iter()
            .map(|range| [range.start, range.end])
            .collect();
        let active: String = (0..=state.text().len())
            .flat_map(|at| [Assoc::Before, Assoc::After].map(|side| (at, side)))
            .map(|(at, side)| {
                if xml.is_active_at_utf16(&state, at, side).unwrap() {
                    'X'
                } else {
                    '-'
                }
            })
            .collect();
        assert_eq!(json!(outer), row["nodes"], "{name}: outer geometry");
        assert_eq!(json!(mounts), row["mounts"], "{name}: XML mounts");
        assert_eq!(json!(regions), row["regions"], "{name}: XML regions");
        assert_eq!(json!(active), row["active"], "{name}: XML ownership");
    }
}
