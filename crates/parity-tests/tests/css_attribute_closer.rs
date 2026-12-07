use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{
        IndentOptions, StreamSettings,
        css::{
            CssDocument,
            CssNodeKind::{AttributeSelector, Error},
            CssPropertySnapshot, css_completion_source_with_properties,
        },
    },
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/css_attribute_closer.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn source(case: &Value) -> String {
    case["input"].as_str().unwrap().replace('§', "")
}

fn assert_snapshot(doc: &CssDocument, case: &Value) {
    let name = case["name"].as_str().unwrap();
    let source = source(case);
    assert_eq!(doc.text().as_str(), source, "document for {name}");
    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| {
            let range = node.range();
            let depth = std::iter::successors(node.parent(), |node| node.parent()).count();
            json!([node.kind().name(), range.start, range.end, depth])
        })
        .collect();
    assert_eq!(json!(nodes), case["nodes"], "tree for {name}");

    let highlights: Vec<_> = doc
        .highlights(0..source.len())
        .unwrap()
        .map(|span| json!([span.range.start, span.range.end, span.tags[0].name()]))
        .collect();
    assert_eq!(
        json!(highlights),
        case["highlights"],
        "highlights for {name}"
    );

    let mut start = 0;
    let lines: Vec<_> = source
        .split('\n')
        .map(|line| {
            let end = start + line.len();
            let indent =
                doc.indentation(start, StreamSettings::default(), IndentOptions::default());
            let fold = doc
                .foldable(start, end)
                .map(|range| [range.start, range.end]);
            start = end + 1;
            json!([indent, fold])
        })
        .collect();
    assert_eq!(json!(lines), case["lines"], "line services for {name}");

    let properties = CssPropertySnapshot::from_style_keys(["width", "color"]);
    let mut pos = 0;
    let completion: Vec<_> = case["input"]
        .as_str()
        .unwrap()
        .split_inclusive('§')
        .filter_map(|part| part.strip_suffix('§'))
        .map(|part| {
            pos += part.len();
            [false, true].map(|explicit| {
                css_completion_source_with_properties(doc, pos, explicit, &properties).map(
                    |result| {
                        let items: Vec<_> = result
                            .options
                            .iter()
                            .map(|item| json!([item.label, item.kind, item.insert]))
                            .collect();
                        json!([result.from, result.to, items])
                    },
                )
            })
        })
        .collect();
    assert_eq!(
        json!(completion),
        case["completion"],
        "completion for {name}"
    );
}

#[test]
fn attribute_closer_matches_pinned_css() {
    for case in cases() {
        assert_snapshot(&CssDocument::parse(Text::new(source(&case))), &case);
    }
}

#[test]
fn removing_and_restoring_the_closer_matches_fresh_css() {
    let broken = cases()
        .find(|case| case["name"] == "unicode-broken")
        .unwrap();
    let repaired = cases()
        .find(|case| case["name"] == "unicode-repaired")
        .unwrap();
    let text = source(&repaired);
    let pos = text.find(']').unwrap();
    let clean = CssDocument::parse(Text::new(&text));

    let remove = ChangeSet::single(Change::new(pos..pos + 1, "")).unwrap();
    let after_remove = clean.reparse(&remove).unwrap();
    assert_snapshot(&after_remove, &broken);

    let restore = ChangeSet::single(Change::new(pos..pos, "]")).unwrap();
    assert_snapshot(&after_remove.reparse(&restore).unwrap(), &repaired);
}

#[test]
fn incomplete_attributes_recover_at_the_block_opener() {
    let large = |len| {
        format!(
            "a[data{}{{ color: red; }}",
            " ".repeat(len - "a[data".len())
        )
    };
    for (source, at) in [
        ("a[ { color: red; }", 3),
        ("a[data= { color: red; }", 23),
        (&large(4096), 4096),
        (&large(4097), 4097),
        (&large(65_536), 65_536),
    ] {
        let doc = CssDocument::parse(Text::new(source));
        let attr = doc
            .nodes()
            .find(|node| node.kind() == AttributeSelector)
            .unwrap();
        let last = attr.children().last().unwrap();
        assert_eq!((last.kind(), last.range()), (Error, at..at));
    }
}
