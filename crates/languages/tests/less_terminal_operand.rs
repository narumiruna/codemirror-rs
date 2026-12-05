use codemirror_languages::language::{
    IndentOptions, StreamSettings,
    css::CssPropertySnapshot,
    less::{LessDocument, less_completion_source_with_properties},
};
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

#[test]
fn missing_operand_preserves_less_delimiters_and_editor_services_after_edits() {
    for line in include_str!("fixtures/less_terminal_operand.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = case["name"].as_str().unwrap();
        let source = case["source"].as_str().unwrap();
        let cut = offset(&case["change"][0])..offset(&case["change"][1]);
        let insert = case["change"][2].as_str().unwrap();
        assert_eq!(&source[cut.clone()], insert, "{name}");
        let base = LessDocument::parse(Text::new(source));
        check(&base, &case["intact"], name);

        let delete = ChangeSet::single(Change::new(cut.clone(), "")).unwrap();
        let edited = base.reparse(&delete).unwrap();
        let mut after = source.to_owned();
        after.replace_range(cut.clone(), "");
        assert_eq!(edited.text().as_str(), after, "{name}");
        assert_eq!(edited.reuse_stats(), Default::default(), "{name}");
        check(&edited, &case["edited"], name);
        check(
            &LessDocument::parse(Text::new(after)),
            &case["edited"],
            name,
        );

        let restore = ChangeSet::single(Change::new(cut.start..cut.start, insert)).unwrap();
        let restored = edited.reparse(&restore).unwrap();
        assert_eq!(restored.text().as_str(), source, "{name}");
        check(&restored, &case["intact"], name);
    }
}

fn check(doc: &LessDocument, expected: &Value, name: &str) {
    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| {
            let range = node.range();
            let depth = std::iter::successors(node.parent(), |node| node.parent()).count();
            json!([node.kind().name(), range.start, range.end, depth])
        })
        .collect();
    assert_eq!(json!(nodes), expected["nodes"], "{name}: tree");

    let settings = StreamSettings {
        indent_unit: 3,
        ..StreamSettings::default()
    };
    for row in expected["lines"].as_array().unwrap() {
        let (start, end) = (offset(&row[0]), offset(&row[1]));
        let indent = doc.indentation(start, settings, IndentOptions::default());
        let fold = doc
            .foldable(start, end)
            .map(|range| [range.start, range.end]);
        assert_eq!(
            json!([start, end, indent, fold]),
            *row,
            "{name}: line {start}"
        );
    }
    let properties = CssPropertySnapshot::from_style_keys(["height", "minWidth"]);
    for row in expected["completions"].as_array().unwrap() {
        let pos = offset(&row[0]);
        let result = less_completion_source_with_properties(doc, pos, false, &properties)
            .unwrap_or_else(|| panic!("{name}: no completion at {pos}"));
        let options: Vec<_> = result
            .options
            .iter()
            .map(|item| json!([item.label, item.kind, item.insert]))
            .collect();
        assert_eq!(
            json!([pos, result.from, result.to, options]),
            *row,
            "{name}: completion"
        );
    }
}

fn offset(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}
