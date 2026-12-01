use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{
        html::{
            HtmlDocument, HtmlEmbeddedDocument, HtmlNestedAttribute, HtmlNestedParser, HtmlNesting,
            HtmlNode, HtmlOptions,
        },
        json::JsonDocument,
    },
};
use serde_json::{Value, json};

fn snapshot(doc: &HtmlDocument) -> Value {
    fn visit(node: HtmlNode<'_>, depth: usize, rows: &mut Vec<Value>) {
        let range = node.range();
        rows.push(json!([depth, node.kind().name(), range.start, range.end]));
        for child in node.children() {
            visit(child, depth + 1, rows);
        }
    }
    let mut rows = Vec::new();
    visit(doc.root(), 0, &mut rows);
    let mounts: Vec<_> = doc
        .mounts()
        .iter()
        .map(|mount| {
            let (name, text) = match mount.document() {
                HtmlEmbeddedDocument::Css(child) => (child.root().kind().name(), child.text()),
                HtmlEmbeddedDocument::Custom(child) => {
                    let child = child.downcast_ref::<JsonDocument>().unwrap();
                    (child.root().kind().name(), child.text())
                }
                _ => panic!("unexpected mount {mount:?}"),
            };
            let range = mount.range();
            assert_eq!(doc.text().slice(range.clone()), Some(text.as_str()));
            json!([name, range.start, range.end])
        })
        .collect();
    json!({"rows": rows, "mounts": mounts})
}

#[test]
fn stray_less_than_preserves_final_unquoted_value_in_ordinary_opening_tag() {
    let nesting = HtmlNesting {
        nested_attributes: &[HtmlNestedAttribute {
            name: "payload",
            tag_name: Some("Widget"),
            parser: HtmlNestedParser {
                name: "json",
                parse: &|text| Box::new(JsonDocument::parse(text)),
            },
        }],
        ..HtmlNesting::default()
    };
    for line in include_str!("fixtures/html_final_attribute_recovery.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let options = HtmlOptions {
            match_closing_tags: row["matchClosingTags"].as_bool().unwrap(),
            self_closing_tags: row["selfClosingTags"].as_bool().unwrap(),
        };
        let source = row["source"].as_str().unwrap();
        let insert = row["insert"].as_str().unwrap();
        let at = usize::try_from(row["at"].as_u64().unwrap()).unwrap();
        let mut broken = source.to_owned();
        broken.insert_str(at, insert);
        let label = format!("{} {options:?}", row["name"]);
        let parse = |text| HtmlDocument::parse_with_nesting(Text::new(text), options, nesting);
        let initial = parse(source);
        let change = ChangeSet::single(Change::new(at..at, insert)).unwrap();
        let recovered = initial.reparse_with_nesting(&change, nesting).unwrap();
        let remove = ChangeSet::single(Change::new(at..at + insert.len(), "")).unwrap();
        let repaired = recovered.reparse_with_nesting(&remove, nesting).unwrap();

        assert_eq!(recovered.text().as_str(), broken);
        assert_eq!(snapshot(&recovered), row["recovered"], "insert: {label}");
        assert_eq!(
            snapshot(&parse(&broken)),
            row["recovered"],
            "fresh: {label}"
        );
        assert_eq!(repaired.text().as_str(), source);
        assert_eq!(snapshot(&repaired), row["initial"], "repair: {label}");
        assert_eq!(snapshot(&initial), row["initial"], "retained: {label}");
    }
}
