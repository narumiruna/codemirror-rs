use std::ops::Range;

use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{
        html::{
            HtmlDocument, HtmlEmbeddedDocument, HtmlEmbeddedLanguage, HtmlNestedAttribute,
            HtmlNestedLanguage, HtmlNestedParser, HtmlNesting, HtmlNode, HtmlOptions,
        },
        jinja::JinjaDocument,
        json::JsonDocument,
    },
};
use serde_json::{Value, json};

fn snapshot(document: &HtmlDocument) -> Value {
    fn visit(node: HtmlNode<'_>, depth: usize, source: &Text, rows: &mut Vec<Value>) {
        let range = node.range();
        assert!(source.slice(range.clone()).is_some(), "{range:?}");
        rows.push(json!([depth, node.kind().name(), range.start, range.end]));
        for child in node.children() {
            visit(child, depth + 1, source, rows);
        }
    }
    let mut rows = Vec::new();
    visit(document.root(), 0, document.text(), &mut rows);
    let mounts: Vec<_> = document
        .mounts()
        .iter()
        .map(|mount| {
            use HtmlEmbeddedLanguage::*;
            let (kind, text) = match (mount.language(), mount.document()) {
                (Css, HtmlEmbeddedDocument::Css(child)) => ("css", child.text()),
                (JavaScript, HtmlEmbeddedDocument::Javascript(child)) => ("js", child.text()),
                (TypeScript, HtmlEmbeddedDocument::Javascript(child)) => ("ts", child.text()),
                (Custom("custom-json"), HtmlEmbeddedDocument::Custom(child)) => (
                    "custom-json",
                    child.downcast_ref::<JsonDocument>().unwrap().text(),
                ),
                _ => panic!("unexpected mount: {mount:?}"),
            };
            let range = mount.range();
            assert_eq!(document.text().slice(range.clone()), Some(text.as_str()));
            json!([kind, range.start, range.end])
        })
        .collect();
    json!({"rows": rows, "mounts": mounts})
}

fn edit(range: Range<usize>, insert: &str) -> ChangeSet {
    ChangeSet::single(Change::new(range, insert)).unwrap()
}

#[test]
fn stray_less_than_before_a_final_raw_attribute_value_matches_the_pins() {
    let parser = HtmlNestedParser {
        name: "custom-json",
        parse: &|text| Box::new(JsonDocument::parse(text)),
    };
    let nesting = HtmlNesting {
        nested_languages: &[HtmlNestedLanguage {
            tag: "textarea",
            attrs: Some(&|attrs| attrs.get("mode") == Some(&"😀")),
            parser,
        }],
        nested_attributes: &[HtmlNestedAttribute {
            name: "mode",
            tag_name: Some("textarea"),
            parser,
        }],
    };
    for row in include_str!("fixtures/html_raw_attribute_recovery.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let options = HtmlOptions {
            match_closing_tags: row["matchClosingTags"].as_bool().unwrap(),
            self_closing_tags: row["selfClosingTags"].as_bool().unwrap(),
        };
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let broken = row["broken"].as_str().unwrap();
        let insert = row["insert"].as_str().unwrap();
        let at = usize::try_from(row["at"].as_u64().unwrap()).unwrap();
        let initial = HtmlDocument::parse_with_nesting(Text::new(source), options, nesting);
        assert_eq!(
            snapshot(&initial),
            row["initial"],
            "initial: {name}, {options:?}"
        );
        let changed = initial
            .reparse_with_nesting(&edit(at..at, insert), nesting)
            .unwrap();
        assert_eq!(changed.text().as_str(), broken);
        assert_eq!(
            snapshot(&changed),
            row["recovered"],
            "edit: {name}, {options:?}"
        );
        let fresh = HtmlDocument::parse_with_nesting(Text::new(broken), options, nesting);
        assert_eq!(
            snapshot(&fresh),
            row["recovered"],
            "fresh: {name}, {options:?}"
        );
        let repaired = changed
            .reparse_with_nesting(&edit(at..at + insert.len(), ""), nesting)
            .unwrap();
        assert_eq!(repaired.text().as_str(), source);
        assert_eq!(
            snapshot(&repaired),
            row["initial"],
            "repair: {name}, {options:?}"
        );
        assert_eq!(
            snapshot(&initial),
            row["initial"],
            "retained: {name}, {options:?}"
        );
    }
}

#[test]
fn recovered_raw_attribute_does_not_select_a_route_across_a_template_gap() {
    let body = "const n: string = \"🍵\";\r\n";
    let source = format!("<script type=<text/type{{{{ hole }}}}script>{body}</script>");
    let doc = JinjaDocument::parse(Text::new(&source));
    let html = doc.html().unwrap().document();
    assert!(html.mounts().is_empty());

    let gap = "{{ hole }}";
    let from = source.find(gap).unwrap();
    let edited = doc.reparse(&edit(from..from + gap.len(), "")).unwrap();
    let projected = edited.html().unwrap();
    assert_eq!(projected.document().text().as_str(), html.text().as_str());
    let [mount] = projected.document().mounts() else {
        panic!("missing TypeScript mount")
    };
    assert_eq!(mount.language(), HtmlEmbeddedLanguage::TypeScript);
    let start = edited.text().as_str().find(body).unwrap();
    assert_eq!(
        projected.source_ranges(mount.range()).unwrap(),
        vec![start..start + body.len()]
    );
}
