use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    Transaction,
    language::{
        BidiIsolateOptions, IndentOptions,
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        fold::foldable_in_state,
        get_indentation,
        lezer::{ISOLATE, Isolation, LrStateExt, SyntaxTree},
        rust::viewport_bidi_isolate_marks,
    },
    language_data::{NativeLanguage, NativeSyntax, attached_language_snapshot, rust_language},
    view::{EditorView, LrViewportExt, Viewport, bidi::Direction},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/rust_explicit_separator.jsonl")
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

fn check(state: &EditorState, expected: &Value, viewport: bool, label: &str) {
    let nodes = if viewport {
        let output = state
            .lr_syntax_tree(NativeLanguage::Rust, state.text().len())
            .unwrap();
        assert!(output.complete);
        lr_rows(&output.tree)
    } else {
        let snapshot = attached_language_snapshot(state).unwrap();
        let NativeSyntax::Rust(doc) = snapshot.syntax() else {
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
        json!(
            doc.nodes()
                .map(|node| {
                    let range = node.range();
                    let depth =
                        std::iter::successors(node.parent(), |parent| parent.parent()).count();
                    let ty = node.node_type().unwrap();
                    json!([depth, ty.term(), ty.name(), range.start, range.end])
                })
                .collect::<Vec<_>>()
        )
    };
    assert_eq!(nodes, expected["nodes"], "nodes: {label}");
    for line in expected["lines"].as_array().unwrap() {
        let (from, to, indent, fold): (usize, usize, Option<usize>, Option<[usize; 2]>) =
            serde_json::from_value(line.clone()).unwrap();
        assert_eq!(
            get_indentation(state, from, IndentOptions::default(), None).unwrap(),
            indent,
            "indent at {from}: {label}"
        );
        assert_eq!(
            foldable_in_state(state, from, to).map(|r| [r.start, r.end]),
            fold,
            "fold at {from}..{to}: {label}"
        );
    }
}

fn cases(viewport: bool) {
    for row in fixtures() {
        let separator = row["separator"].as_str();
        let policy =
            separator.map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()));
        let source = row["source"].as_str().unwrap();
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        for strict in [false, true] {
            let language = rust_language().configure(Some(strict), None);
            let label = format!("{} {separator:?}, strict={strict}", row["name"]);
            if !viewport && separator.is_none() && strict {
                assert_eq!(
                    lr_rows(&language.parse(source).unwrap()),
                    row["raw"],
                    "{label} raw"
                );
            }
            let parser = if viewport {
                language.viewport_extension()
            } else {
                language.extension()
            };
            let state =
                EditorState::with_extensions(source, Extension::group([policy.clone(), parser]))
                    .unwrap();
            let mut view = EditorView::<()>::new(state);
            let retained = view.state().clone();
            check(&retained, &row["before"], viewport, &label);
            let change = ChangeSet::single(Change::new(from..to, insert.as_str())).unwrap();
            view.update(Transaction::new(change), (), |_| (None, ()))
                .unwrap();
            assert_eq!(view.state().text().as_str(), row["edited"]);
            check(view.state(), &row["after"], viewport, &label);
            check(&retained, &row["before"], viewport, &label);
        }
    }
}

#[test]
fn synchronous_rust_respects_editor_line_policy() {
    cases(false);
}

#[test]
fn viewport_rust_respects_editor_line_policy() {
    cases(true);
}

#[test]
fn published_rust_bidi_marks_match_the_pin() {
    let options = BidiIsolateOptions {
        always_isolate: true,
        ..Default::default()
    };
    for row in fixtures() {
        let policy = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |s| LINE_SEPARATOR.of(s.into()));
        let state = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            Extension::group([policy, rust_language().viewport_extension()]),
        )
        .unwrap();
        let mut view = EditorView::<()>::new(state);
        let check = |state: &EditorState, stage: &str| {
            let marks =
                viewport_bidi_isolate_marks(state, &Viewport::complete(state.text()), options)
                    .unwrap();
            let ranges: Vec<_> = marks
                .iter(0)
                .map(|mark| {
                    assert_eq!(mark.value.class(), "cm-iso");
                    assert_eq!(mark.value.bidi_direction(), None);
                    assert!(state.text().is_valid_range(mark.from..mark.to));
                    [mark.from, mark.to]
                })
                .collect();
            assert_eq!(
                json!(ranges),
                row[stage]["marks"],
                "{} {stage}",
                row["name"]
            );
        };
        let retained = view.state().clone();
        check(&retained, "before");
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        let change = ChangeSet::single(Change::new(from..to, insert)).unwrap();
        view.update(Transaction::new(change), (), |_| (None, ()))
            .unwrap();
        check(view.state(), "after");
        check(&retained, "before");
    }
}

#[test]
fn rust_line_policy_keeps_only_compatible_stages_and_services_require_publication() {
    const RUST: NativeLanguage = NativeLanguage::Rust;
    let first = "// 😀\rfn hidden() {}\r\n";
    let source = format!(
        "{first}fn visible() {{\r\n{}  /* 😀 אב */\r\n}}\r\n",
        "  let value = 123;\r\n".repeat(470)
    );
    let label = source.find("fn visible()").unwrap();
    let open = label + "fn visible() ".len();
    let tail = source.find("  /*").unwrap();
    let close = source.rfind('}').unwrap();
    let len = source.len();
    let slot = Compartment::new();
    let language = rust_language().with_node_props(&[
        ISOLATE.add(|row| row.is("BlockComment").then_some(Some(Isolation::Rtl)))
    ]);
    let state = EditorState::with_extensions(
        &source,
        Extension::group([
            slot.of(Extension::default()),
            language.viewport_extension(),
            bracket_matching(BracketMatchingOptions::default()),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    view.set_viewport_geometry(
        Viewport::around(view.state().text(), std::iter::once(0..open + 1)).unwrap(),
    )
    .unwrap();
    view.set_selection(EditorSelection::single(open, open))
        .unwrap();
    let retained = view.state().clone();
    let prefix = retained.lr_syntax_tree(RUST, 0).unwrap();
    let ticket = view.lr_idle_work(RUST).unwrap();
    assert!(
        view.ensure_lr_syntax_tree(RUST, len, 30_000)
            .unwrap()
            .unwrap()
            .complete
    );
    let change_policy = |view: &mut EditorView<()>, value: &str| {
        view.update(
            Transaction::default()
                .with_effects([slot.reconfigure(LINE_SEPARATOR.of(value.into()))]),
            (),
            |_| (None, ()),
        )
        .unwrap()
    };
    change_policy(&mut view, "||");
    assert!(view.run_lr_idle(RUST, &ticket, 100).unwrap().is_none());
    assert!(!view.lr_syntax_tree_available(RUST, len));
    let current = view.state().lr_syntax_tree(RUST, 0).unwrap();
    let stage = view
        .ensure_lr_syntax_tree(RUST, len, 30_000)
        .unwrap()
        .unwrap();
    change_policy(&mut view, "\n");
    assert!(Arc::ptr_eq(
        &current,
        &view.state().lr_syntax_tree(RUST, 0).unwrap()
    ));
    assert!(view.lr_syntax_tree_available(RUST, len));
    assert!(view.state().lr_syntax_tree(RUST, len).is_none());
    let viewport = Viewport::around(view.state().text(), std::iter::once(tail..len)).unwrap();
    let options = BidiIsolateOptions {
        always_isolate: true,
        ..Default::default()
    };
    let marks =
        |state: &EditorState| viewport_bidi_isolate_marks(state, &viewport, options).unwrap();
    let fold = |state: &EditorState| foldable_in_state(state, label, open + 1);
    let indent =
        |state: &EditorState| get_indentation(state, tail, IndentOptions::default(), None).unwrap();
    assert!(marks(view.state()).iter(0).next().is_none());
    assert_eq!(fold(view.state()), None);
    assert_eq!(indent(view.state()), None);
    assert!(
        state_bracket_matches(view.state())
            .unwrap()
            .iter()
            .all(|hit| hit.end.as_ref().is_none_or(|r| r.end <= current.parsed_to))
    );

    assert!(view.force_lr_parsing(RUST, len, 0).unwrap());
    assert!(Arc::ptr_eq(
        &stage,
        &view.state().lr_syntax_tree(RUST, len).unwrap()
    ));
    let found = marks(view.state());
    let mark = found.iter(0).next().unwrap();
    assert_eq!(mark.value.bidi_direction(), Some(Direction::Rtl));
    assert_eq!(
        view.state().text().slice(mark.from..mark.to),
        Some("/* 😀 אב */")
    );
    assert_eq!(fold(view.state()), Some(open + 1..close));
    assert_eq!(indent(view.state()), Some(2));
    assert_eq!(
        state_bracket_matches(view.state()).unwrap()[0].end,
        Some(close..close + 1)
    );
    assert!(Arc::ptr_eq(
        &prefix,
        &retained.lr_syntax_tree(RUST, 0).unwrap()
    ));
    let comment_end = |tree: &SyntaxTree| tree.root().children().next().unwrap().range().end;
    assert_eq!(comment_end(&prefix.tree), first.find('\r').unwrap());
    assert_eq!(comment_end(&stage.tree), first.find("\r\n").unwrap());
    assert!(marks(&retained).iter(0).next().is_none());
}
