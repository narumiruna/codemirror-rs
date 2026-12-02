use codemirror_languages::language::{
    IndentOptions, StreamSettings,
    css::{CssDocument, CssNodeKind, CssPropertySnapshot, css_completion_source_with_properties},
};
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/css_terminal_operand.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn source(case: &Value) -> String {
    case["input"].as_str().unwrap().replace('§', "")
}

fn parse(case: &Value) -> CssDocument {
    let text = Text::new(source(case));
    if case["inline"] == true {
        CssDocument::parse_styles(text)
    } else {
        CssDocument::parse(text)
    }
}

fn assert_snapshot(doc: &CssDocument, case: &Value) {
    let name = case["name"].as_str().unwrap();
    let source = source(case);
    assert_eq!(doc.text().as_str(), source, "source for {name}");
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
    assert_eq!(json!(highlights), case["highlights"], "paint for {name}");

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

    let properties = CssPropertySnapshot::from_style_keys(["width", "height"]);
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
                        let options: Vec<_> = result
                            .options
                            .iter()
                            .take(3)
                            .map(|item| json!([item.label, item.kind, item.insert]))
                            .collect();
                        json!([result.from, result.to, result.options.len(), options])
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
fn terminal_operand_matches_pinned_css() {
    for case in cases() {
        assert_snapshot(&parse(&case), &case);
    }
}

#[test]
fn terminal_operand_repair_round_trip_matches_pinned_css() {
    for (broken, repaired, operand) in [
        ("sheet-semicolon", "sheet-repaired", "1px"),
        ("inline-eof", "inline-repaired", "2"),
    ] {
        let broken = cases().find(|case| case["name"] == broken).unwrap();
        let repaired = cases().find(|case| case["name"] == repaired).unwrap();
        let clean = parse(&repaired);
        let at = source(&repaired).find(&format!("  {operand}")).unwrap() + 2;
        let remove = ChangeSet::single(Change::new(at..at + operand.len(), "")).unwrap();
        let draft = clean.reparse(&remove).unwrap();
        assert_snapshot(&draft, &broken);
        assert_eq!(draft.reuse_stats(), Default::default());
        let insert = ChangeSet::single(Change::new(at..at, operand)).unwrap();
        assert_snapshot(&draft.reparse(&insert).unwrap(), &repaired);
        assert_snapshot(&clean, &repaired);
    }
}

#[test]
fn terminal_retry_caps_the_value_and_trailing_whitespace() {
    use CssNodeKind::{BinaryExpression, Error};

    for (fragment_bytes, recover) in [(4096, true), (4097, false)] {
        // Recovery counts the synthetic `--p:` prefix in its fragment limit.
        let spaces = " ".repeat(fragment_bytes - "--p: 2px +".len());
        let text = format!("width: 2px +{spaces}");
        let doc = CssDocument::parse_styles(Text::new(&text));
        assert_eq!(
            doc.nodes().any(|node| {
                node.kind() == Error
                    && node.range() == (text.len()..text.len())
                    && node
                        .parent()
                        .is_some_and(|parent| parent.kind() == BinaryExpression)
            }),
            recover,
            "{fragment_bytes} bytes"
        );
    }
}

#[test]
fn terminal_retry_leaves_other_malformed_values_on_the_local_path() {
    use CssNodeKind::{BinaryExpression, PropertyName};

    for value in ["+", "calc(2px +", "calc(2px + ) *"] {
        let text = format!("width: {value}; height: 2px;");
        let doc = CssDocument::parse_styles(Text::new(&text));
        assert!(
            !doc.nodes().any(|node| node.kind() == BinaryExpression),
            "{text}"
        );
        let properties: Vec<_> = doc
            .nodes()
            .filter(|node| node.kind() == PropertyName)
            .map(|node| &text[node.range()])
            .collect();
        assert_eq!(properties, ["width", "height"], "{text}");
    }
}
