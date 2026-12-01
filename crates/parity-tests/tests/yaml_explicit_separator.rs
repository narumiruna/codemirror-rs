use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{
        IndentOptions,
        fold::foldable_in_state,
        get_indentation,
        lezer::{LrStateExt, SyntaxTree},
        yaml::{YamlDocument, YamlNode},
    },
    language_data::{NativeSyntax, attached_language_snapshot, yaml_language},
    view::{EditorView, LrViewportExt, Viewport},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/yaml_explicit_separator.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn lr_rows(tree: &SyntaxTree) -> Value {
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

fn editor_rows(doc: &YamlDocument) -> Value {
    fn collect(doc: &YamlDocument, node: &YamlNode, depth: usize, out: &mut Vec<Value>) {
        let term = node.term().unwrap();
        let row = doc.node_type(term).unwrap();
        let range = node.range();
        out.push(json!([depth, term, row.name(), range.start, range.end]));
        for child in node.children() {
            collect(doc, child, depth + 1, out);
        }
    }
    let mut rows = Vec::new();
    collect(doc, doc.root(), 0, &mut rows);
    json!(rows)
}

fn check_line_services(state: &EditorState, expected: &Value, label: &str) {
    for row in expected["lines"].as_array().unwrap() {
        let (from, to, indent, fold): (usize, usize, Option<usize>, Option<[usize; 2]>) =
            serde_json::from_value(row.clone()).unwrap();
        assert_eq!(
            get_indentation(state, from, IndentOptions::default(), None).unwrap(),
            indent,
            "indent at {from}: {label}"
        );
        assert_eq!(
            foldable_in_state(state, from, to).map(|range| [range.start, range.end]),
            fold,
            "fold at {from}..{to}: {label}"
        );
    }
}

fn run_cases(published: bool) {
    for row in fixtures() {
        let separator = row["separator"].as_str();
        let policy = separator.map_or_else(Extension::default, |s| LINE_SEPARATOR.of(s.into()));
        let source = row["source"].as_str().unwrap();
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        for strict in [false, true] {
            let language = yaml_language().configure(Some(strict), None);
            let label = format!("{} {separator:?}, strict={strict}", row["name"]);
            if !published && separator.is_none() && strict {
                assert_eq!(
                    lr_rows(&language.parse(source).unwrap()),
                    row["raw"],
                    "{label} raw"
                );
            }
            let parser = if published {
                language.viewport_extension()
            } else {
                language.extension()
            };
            let state =
                EditorState::with_extensions(source, Extension::group([policy.clone(), parser]))
                    .unwrap();
            let mut view = EditorView::<()>::new(state);
            let retained = view.state().clone();
            let check = |state: &EditorState, expected: &Value| {
                let nodes = if published {
                    let output = state.yaml_syntax_tree(state.text().len()).unwrap();
                    assert!(output.complete);
                    lr_rows(&output.tree)
                } else {
                    let snapshot = attached_language_snapshot(state).unwrap();
                    let NativeSyntax::Yaml(doc) = snapshot.syntax() else {
                        unreachable!()
                    };
                    let lines: Vec<_> = (1..=doc.syntax_lines().line_count())
                        .map(|n| {
                            let line = doc.syntax_lines().line(n).unwrap().range;
                            json!([line.start, line.end])
                        })
                        .collect();
                    let expected_lines: Vec<_> = expected["lines"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|line| json!([line[0], line[1]]))
                        .collect();
                    assert_eq!(lines, expected_lines, "line bounds: {label}");
                    editor_rows(doc)
                };
                assert_eq!(nodes, expected["nodes"], "nodes: {label}");
                check_line_services(state, expected, &label);
            };
            check(&retained, &row["before"]);
            let change = ChangeSet::single(Change::new(from..to, insert.as_str())).unwrap();
            view.update(Transaction::new(change), (), |_| (None, ()))
                .unwrap();
            assert_eq!(view.state().text().as_str(), row["edited"]);
            check(view.state(), &row["after"]);
            check(&retained, &row["before"]);
        }
    }
}

#[test]
fn synchronous_yaml_uses_the_effective_editor_line_policy() {
    run_cases(false);
}

#[test]
fn viewport_yaml_uses_the_effective_editor_line_policy() {
    run_cases(true);
}

#[test]
fn synchronous_policy_reconfiguration_rebuilds_only_when_effective_policy_changes() {
    let row = |separator| {
        fixtures()
            .find(|row| row["name"] == "comment and pair" && row["separator"].as_str() == separator)
            .unwrap()
    };
    let default = row(None);
    let explicit = row(Some("||"));
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        default["source"].as_str().unwrap(),
        Extension::group([
            slot.of(Extension::default()),
            yaml_language().configure(Some(true), None).extension(),
        ]),
    )
    .unwrap();
    let retained = attached_language_snapshot(&state).unwrap();
    let reconfigure = |value: &str| {
        Transaction::default().with_effects([slot.reconfigure(LINE_SEPARATOR.of(value.into()))])
    };
    state.update(reconfigure("||")).unwrap();
    let snapshot = attached_language_snapshot(&state).unwrap();
    let check = |syntax: &NativeSyntax, row: &Value| {
        let NativeSyntax::Yaml(doc) = syntax else {
            unreachable!()
        };
        assert_eq!(editor_rows(doc), row["before"]["nodes"]);
    };
    check(retained.syntax(), &default);
    check(snapshot.syntax(), &explicit);
    state.update(reconfigure("\n")).unwrap();
    assert!(Arc::ptr_eq(
        &snapshot,
        &attached_language_snapshot(&state).unwrap()
    ));
    state.update(reconfigure("")).unwrap();
    check(
        attached_language_snapshot(&state).unwrap().syntax(),
        &default,
    );
}

#[test]
fn viewport_policy_changes_invalidate_stages_but_equivalent_separators_do_not() {
    let first_line = "# 😀\rinactive: true\r\n";
    let source = format!(
        "{first_line}root:\r\n{}",
        "  - value: \"é😀\"\r\n    count: 1\r\n".repeat(650)
    );
    let slot = Compartment::new();
    let state = EditorState::with_extensions(
        &source,
        Extension::group([
            slot.of(Extension::default()),
            yaml_language().viewport_extension(),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let len = source.len();
    let visible = 0..first_line.len();
    view.set_viewport_geometry(
        Viewport::around(view.state().text(), std::iter::once(visible)).unwrap(),
    )
    .unwrap();
    let retained = view.state().clone();
    let first = retained.yaml_syntax_tree(0).unwrap();
    let ticket = view.yaml_idle_work().unwrap();
    let stage = view.ensure_yaml_syntax_tree(len, 30_000).unwrap().unwrap();
    assert!(stage.complete && !first.complete);
    let reconfigure = |view: &mut EditorView<()>, value: &str| {
        view.update(
            Transaction::default()
                .with_effects([slot.reconfigure(LINE_SEPARATOR.of(value.into()))]),
            (),
            |_| (None, ()),
        )
        .unwrap()
    };
    reconfigure(&mut view, "||");
    assert_eq!(view.state().text().as_str(), source);
    assert!(view.run_yaml_idle(&ticket, 10).unwrap().is_none());
    assert!(!view.yaml_syntax_tree_available(len));
    let current = view.state().yaml_syntax_tree(0).unwrap();
    assert!(!Arc::ptr_eq(&current, &first));
    let new_stage = view.ensure_yaml_syntax_tree(len, 30_000).unwrap().unwrap();
    reconfigure(&mut view, "\n");
    assert!(Arc::ptr_eq(
        &current,
        &view.state().yaml_syntax_tree(0).unwrap()
    ));
    assert!(view.yaml_syntax_tree_available(len));
    assert!(view.force_yaml_parsing(len, 0).unwrap());
    assert!(Arc::ptr_eq(
        &new_stage,
        &view.state().yaml_syntax_tree(len).unwrap()
    ));
    let comment_end = |tree: &SyntaxTree| {
        lr_rows(tree)
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row[2] == "Comment")
            .unwrap()[4]
            .clone()
    };
    assert_eq!(comment_end(&first.tree), first_line.find('\r').unwrap());
    assert_eq!(
        comment_end(&new_stage.tree),
        first_line.find("\r\n").unwrap()
    );
    assert!(Arc::ptr_eq(&first, &retained.yaml_syntax_tree(0).unwrap()));
}
