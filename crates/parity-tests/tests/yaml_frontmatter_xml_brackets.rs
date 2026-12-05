//! Replay bracket matching in an XML body mounted by pinned `yamlFrontmatter`.

use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Transaction,
    language::{
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        lezer::{BRACKET_MATCHING_HANDLE, LrBracketHandle},
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::xml_language,
};
use serde_json::{Value, json};

fn byte(at: &Value) -> usize {
    at.as_u64().unwrap().try_into().unwrap()
}

fn matching(after_cursor: bool) -> Extension {
    bracket_matching(BracketMatchingOptions {
        after_cursor: Some(after_cursor),
        ..Default::default()
    })
}

#[test]
fn xml_body_brackets_match_the_pinned_wrapper_before_and_after_edits() {
    let stock = YamlFrontmatterLanguage::with_xml(xml_language().clone())
        .state_field(Extension::default())
        .extension();
    let open: LrBracketHandle = Arc::new(|node| {
        node.children()
            .find(|child| child.name() == "Attribute")
            .and_then(|attr| {
                attr.children()
                    .find(|child| child.name() == "AttributeName")
            })
            .or_else(|| node.children().find(|child| child.name() == "TagName"))
    });
    let close: LrBracketHandle = Arc::new(|node| node.children().next());
    let configured = YamlFrontmatterLanguage::with_xml(xml_language().with_node_props(&[
        BRACKET_MATCHING_HANDLE.add(move |row| match row.name() {
            "OpenTag" => Some(Some(open.clone())),
            "CloseTag" => Some(Some(close.clone())),
            _ => None,
        }),
    ]))
    .state_field(Extension::default())
    .extension();
    let slot = Compartment::new();
    let options = Compartment::new();
    let create = |source| {
        EditorState::with_extensions(
            source,
            Extension::group([slot.of(stock.clone()), options.of(matching(true))]),
        )
        .unwrap()
    };
    let rows: Vec<Value> = include_str!("fixtures/yaml_frontmatter_xml_brackets.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let source = rows[0]["source"].as_str().unwrap();
    let saved = create(source);
    let mut state = saved.clone();
    let mut failures = Vec::new();
    for row in &rows {
        let step = row["step"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        match step {
            "configured" => state
                .update(Transaction::default().with_effects([slot.reconfigure(configured.clone())]))
                .unwrap(),
            "header-edit" | "body-edit" => {
                let [at, insert] = row["edit"].as_array().unwrap().as_slice() else {
                    unreachable!()
                };
                let at = byte(at);
                let change = Change::new(at..at, insert.as_str().unwrap());
                state
                    .update(Transaction::new(ChangeSet::single(change).unwrap()))
                    .unwrap();
            }
            "before-only" => state
                .update(Transaction::default().with_effects([options.reconfigure(matching(false))]))
                .unwrap(),
            "retained" => state = saved.clone(),
            "empty-body" | "no-header" => state = create(source),
            "stock" => (),
            other => panic!("unknown step {other}"),
        }
        assert_eq!(state.text().as_str(), source, "{step}");
        let mut query = state.clone();
        for check in row["checks"].as_array().unwrap() {
            let at = byte(&check[0]);
            query
                .update(Transaction::default().with_selection(EditorSelection::single(at, at)))
                .unwrap();
            let hits = state_bracket_matches(&query).unwrap();
            assert!(hits.len() <= 1);
            let actual = json!(hits.first().map(|hit| {
                let range = |r: &std::ops::Range<usize>| {
                    assert!(query.text().is_valid_range(r.clone()));
                    assert!(!query.text().splits_raw_crlf(r.start));
                    assert!(!query.text().splits_raw_crlf(r.end));
                    [r.start, r.end]
                };
                (range(&hit.start), hit.end.as_ref().map(range), hit.matched)
            }));
            if actual != check[1] {
                failures.push(format!(
                    "{step} byte {at}: expected {}, got {actual}",
                    check[1]
                ));
            }
        }
        for (at, _) in source.match_indices("\r\n") {
            query
                .update(
                    Transaction::default().with_selection(EditorSelection::single(at + 1, at + 1)),
                )
                .unwrap();
            assert!(
                state_bracket_matches(&query).unwrap().is_empty(),
                "{step}: split CRLF"
            );
        }
    }
    assert!(
        failures.is_empty(),
        "{} differences:\n{}",
        failures.len(),
        failures
            .iter()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );

    let at = source.find("<root").unwrap() + 2;
    let without_matching =
        EditorState::create(source, Some(EditorSelection::single(at, at)), stock).unwrap();
    assert!(state_bracket_matches(&without_matching).unwrap().is_empty());
}
