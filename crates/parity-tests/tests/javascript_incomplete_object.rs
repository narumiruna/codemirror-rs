//! Pinned JavaScript-family recovery and editor services for incomplete objects.
//! Verify the fixture with `fixtures/javascript_incomplete_object.mjs`.

use std::num::NonZeroUsize;

use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{
        IndentOptions, StreamSettings, TagModifier,
        javascript::{JavascriptDocument, JavascriptOptions},
        lezer::ReuseStats,
    },
};
use serde_json::{Value, json};

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn check(doc: &JavascriptDocument, step: &Value, probe: std::ops::Range<usize>, context: &str) {
    let settings = StreamSettings {
        tab_size: NonZeroUsize::new(5).unwrap(),
        indent_unit: 3,
    };
    let lines: Vec<_> = (1..=doc.text().line_count())
        .map(|n| {
            let line = doc.text().line(n).unwrap();
            let indent = doc.indentation(line.range.start, settings, IndentOptions::default());
            let fold = doc
                .foldable(line.range.start, line.range.end)
                .map(|range| [range.start, range.end]);
            json!([indent, fold])
        })
        .collect();
    assert_eq!(json!(lines), step["lines"], "indent and fold: {context}");

    let styles: Vec<_> = doc
        .highlights(probe)
        .unwrap()
        .flat_map(|span| {
            span.tags.iter().filter_map(move |tag| {
                let style = match (tag.name(), tag.modifiers()) {
                    ("propertyName", []) => "propertyName",
                    ("propertyName", [TagModifier::Definition]) => "propertyName.definition",
                    ("variableName", [TagModifier::Definition]) => "variableName.definition",
                    _ => return None,
                };
                Some(json!([span.range.start, span.range.end, style]))
            })
        })
        .collect();
    assert_eq!(
        json!(styles),
        step["styles"],
        "property highlight: {context}"
    );

    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| {
            let range = node.range();
            assert!(doc.text().slice(range.clone()).is_some(), "{context}");
            let depth = std::iter::successors(node.parent(), |parent| parent.parent()).count();
            json!([depth, node.kind().name(), range.start, range.end])
        })
        .collect();
    assert_eq!(json!(nodes), step["nodes"], "syntax tree: {context}");
}

#[test]
fn incomplete_objects_use_the_pinned_recovery_tree_before_and_after_repair() {
    for row in include_str!("fixtures/javascript_incomplete_object.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let options = JavascriptOptions {
            typescript: mode.starts_with("ts"),
            jsx: mode.ends_with('x'),
        };
        let start = number(&row["probe"][0]);
        let probe = start..start + number(&row["probe"][1]);
        let initial = row["source"].as_str().unwrap();
        let mut source = initial.to_owned();
        let mut edited = JavascriptDocument::parse_with_options(Text::new(&source), options);
        for (index, step) in row["states"].as_array().unwrap().iter().enumerate() {
            let context = format!("{mode} {} step {index}", row["name"]);
            let previous_recovered = edited.is_recovered();
            if let Some(edit) = step["edit"].as_array() {
                let range = number(&edit[0])..number(&edit[1]);
                let insert = edit[2].as_str().unwrap();
                edited = edited
                    .reparse(&ChangeSet::single(Change::new(range.clone(), insert)).unwrap())
                    .unwrap();
                source.replace_range(range, insert);
            }
            let fresh = JavascriptDocument::parse_with_options(Text::new(&source), options);
            for doc in [&edited, &fresh] {
                assert_eq!(doc.text().as_str(), source, "{context}");
                assert_eq!(doc.is_recovered(), index == 1, "{context}");
                check(doc, step, probe.clone(), &context);
            }
            if previous_recovered || edited.is_recovered() {
                assert_eq!(edited.reuse_stats(), ReuseStats::default(), "{context}");
            }
        }
        assert_eq!(source, initial, "repair restores the original bytes");
    }
}
