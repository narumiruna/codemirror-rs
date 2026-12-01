use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{
        IndentOptions, fold::foldable_in_state, get_indentation, java::JavaTop, lezer::SyntaxTree,
    },
    language_data::{NativeSyntax, attached_language_snapshot, java_language},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/java_explicit_separator.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn raw_rows(tree: &SyntaxTree) -> Value {
    let mut nodes = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        nodes.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(nodes)
}

fn snapshot(state: &EditorState) -> Value {
    let attached = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Java(doc) = attached.syntax() else {
        panic!("expected a Java document");
    };
    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| {
            let depth = std::iter::successors(node.parent(), |parent| parent.parent()).count();
            let range = node.range();
            json!([depth, node.term(), node.name(), range.start, range.end])
        })
        .collect();
    let lines: Vec<_> = (1..=doc.syntax_lines().line_count())
        .map(|number| {
            let line = doc.syntax_lines().line(number).unwrap().range;
            let indent =
                get_indentation(state, line.start, IndentOptions::default(), None).unwrap();
            let fold = foldable_in_state(state, line.start, line.end);
            json!([
                line.start,
                line.end,
                indent,
                fold.map(|range| [range.start, range.end])
            ])
        })
        .collect();
    json!({"nodes": nodes, "lines": lines})
}

#[test]
fn java_explicit_separator_preserves_lone_cr_in_synchronous_parses() {
    for fixture in fixtures() {
        let top = match fixture["top"].as_str().unwrap() {
            "Program" => JavaTop::Program,
            "ClassContent" => JavaTop::ClassContent,
            name => panic!("unexpected Java top rule {name}"),
        };
        let separator = fixture["separator"].as_str();
        let policy = separator.map_or_else(Extension::default, |s| LINE_SEPARATOR.of(s.into()));
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(fixture["edit"].clone()).unwrap();
        let source = fixture["source"].as_str().unwrap();
        for strict in [false, true] {
            let case = format!("{}, {separator:?}, strict={strict}", fixture["name"]);
            let language = java_language().configure(Some(top), Some(strict), None);
            if separator.is_none() {
                assert_eq!(
                    raw_rows(&language.parse(source).unwrap()),
                    fixture["raw"],
                    "{case} raw"
                );
            }
            let mut state = EditorState::with_extensions(
                source,
                Extension::group([policy.clone(), language.extension()]),
            )
            .unwrap();
            assert_eq!(snapshot(&state), fixture["before"], "{case} before edit");
            let changes = ChangeSet::single(Change::new(from..to, insert.as_str())).unwrap();
            state.update(Transaction::new(changes)).unwrap();
            assert_eq!(state.text().as_str(), fixture["edited"]);
            assert_eq!(snapshot(&state), fixture["after"], "{case} after edit");
        }
    }
}

#[test]
fn java_synchronous_separator_reconfiguration_rebuilds_only_on_policy_change() {
    let row = |separator| {
        fixtures()
            .find(|row| row["name"] == "root comment" && row["separator"].as_str() == separator)
            .unwrap()
    };
    let default = row(None);
    let explicit = row(Some("||"));
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        default["source"].as_str().unwrap(),
        Extension::group([slot.of(Extension::default()), java_language().extension()]),
    )
    .unwrap();
    let old_state = state.clone();
    let reconfigure = |value: &str| {
        Transaction::default().with_effects([slot.reconfigure(LINE_SEPARATOR.of(value.into()))])
    };
    state.update(reconfigure("||")).unwrap();
    assert_eq!(snapshot(&old_state), default["before"]);
    assert_eq!(snapshot(&state), explicit["before"]);
    let saved = attached_language_snapshot(&state).unwrap();
    state.update(reconfigure("\n")).unwrap();
    assert!(Arc::ptr_eq(
        &saved,
        &attached_language_snapshot(&state).unwrap()
    ));
    state.update(reconfigure("")).unwrap();
    assert_eq!(snapshot(&state), default["before"]);
}
