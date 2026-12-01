use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{
        BidiIsolateOptions, IndentOptions,
        fold::foldable_in_state,
        get_indentation,
        go::viewport_bidi_isolate_marks,
        lezer::{ISOLATE, Isolation, LrStateExt, SyntaxTree},
    },
    language_data::{NativeLanguage, NativeSyntax, attached_language_snapshot, go_language},
    view::{EditorView, LrViewportExt, Viewport, bidi::Direction},
};
use serde_json::{Value, json};

const GO: NativeLanguage = NativeLanguage::Go;

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/go_explicit_separator.jsonl")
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
        let output = state.lr_syntax_tree(GO, state.text().len()).unwrap();
        assert!(output.complete);
        lr_rows(&output.tree)
    } else {
        let snapshot = attached_language_snapshot(state).unwrap();
        let NativeSyntax::Go(doc) = snapshot.syntax() else {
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
                    json!([
                        depth,
                        node.node_type().term(),
                        node.node_type().name(),
                        range.start,
                        range.end
                    ])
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

fn check_cases(viewport: bool) {
    for row in fixtures() {
        let separator = row["separator"].as_str();
        let policy =
            separator.map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()));
        let source = row["source"].as_str().unwrap();
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        for strict in [false, true] {
            let language = go_language().configure(Some(strict), None);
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
fn synchronous_go_respects_editor_line_policy() {
    check_cases(false);
}

#[test]
fn viewport_go_respects_editor_line_policy() {
    check_cases(true);
}

#[test]
fn strict_synchronous_go_reconfigures_only_for_a_different_line_policy() {
    let row = |separator| {
        fixtures()
            .find(|row| row["name"] == "line comment" && row["separator"].as_str() == separator)
            .unwrap()
    };
    let default = row(None);
    let explicit = row(Some("||"));
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        default["source"].as_str().unwrap(),
        Extension::group([
            slot.of(Extension::default()),
            go_language().configure(Some(true), None).extension(),
        ]),
    )
    .unwrap();
    let retained = state.clone();
    let reconfigure = |value: &str| {
        Transaction::default().with_effects([slot.reconfigure(LINE_SEPARATOR.of(value.into()))])
    };
    state.update(reconfigure("||")).unwrap();
    check(
        &state,
        &explicit["before"],
        false,
        "after explicit reconfigure",
    );
    assert_eq!(state.text(), retained.text());
    let saved = attached_language_snapshot(&state).unwrap();
    state.update(reconfigure("\n")).unwrap();
    assert!(Arc::ptr_eq(
        &saved,
        &attached_language_snapshot(&state).unwrap()
    ));
    state.update(reconfigure("")).unwrap();
    check(&state, &default["before"], false, "restore default");
    check(&retained, &default["before"], false, "retained default");
}

#[test]
fn go_published_bidi_marks_follow_the_pinned_ranges_and_configured_rows() {
    let options = BidiIsolateOptions {
        always_isolate: true,
        ..Default::default()
    };
    for row in fixtures() {
        let state = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            Extension::group([
                row["separator"]
                    .as_str()
                    .map_or_else(Extension::default, |s| LINE_SEPARATOR.of(s.into())),
                go_language().viewport_extension(),
            ]),
        )
        .unwrap();
        let mut view = EditorView::<()>::new(state);
        let check = |state: &EditorState, key: &str| {
            let ranges: Vec<_> =
                viewport_bidi_isolate_marks(state, &Viewport::complete(state.text()), options)
                    .unwrap()
                    .iter(0)
                    .map(|mark| {
                        assert_eq!(mark.value.class(), "cm-iso");
                        assert_eq!(mark.value.bidi_direction(), None);
                        assert!(state.text().is_valid_range(mark.from..mark.to));
                        [mark.from, mark.to]
                    })
                    .collect();
            assert_eq!(json!(ranges), row[key]["marks"], "{} {key}", row["name"]);
        };
        let retained = view.state().clone();
        check(&retained, "before");
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        view.update(
            Transaction::new(ChangeSet::single(Change::new(from..to, insert)).unwrap()),
            (),
            |_| (None, ()),
        )
        .unwrap();
        check(view.state(), "after");
        check(&retained, "before");
    }

    let mut source = "var value = 123\r\n".repeat(700);
    let tail = source.len();
    source.push_str("/* 😀 אב */");
    let len = source.len();
    let slot = Compartment::new();
    let configured = |direction| {
        go_language().with_node_props(&[
            ISOLATE.add(move |node| node.is("BlockComment").then_some(direction))
        ])
    };
    let state = EditorState::with_extensions(
        &source,
        slot.of(configured(Some(Isolation::Rtl)).viewport_extension()),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let viewport = Viewport::around(view.state().text(), std::iter::once(tail..len)).unwrap();
    let marks =
        |state: &EditorState| viewport_bidi_isolate_marks(state, &viewport, options).unwrap();
    assert!(
        view.ensure_lr_syntax_tree(GO, len, 30_000)
            .unwrap()
            .unwrap()
            .complete
    );
    assert!(view.state().lr_syntax_tree(GO, len).is_none());
    assert!(marks(view.state()).iter(0).next().is_none());
    assert!(view.force_lr_parsing(GO, len, 0).unwrap());
    let retained = view.state().clone();
    let check_rtl = |state: &EditorState| {
        let current = marks(state);
        let mark = current.iter(0).next().unwrap();
        assert_eq!(mark.from..mark.to, tail..len);
        assert_eq!(mark.value.bidi_direction(), Some(Direction::Rtl));
    };
    check_rtl(&retained);
    view.update(
        Transaction::default()
            .with_effects([slot.reconfigure(configured(None).viewport_extension())]),
        (),
        |_| (None, ()),
    )
    .unwrap();
    assert!(view.force_lr_parsing(GO, len, 30_000).unwrap());
    assert!(marks(view.state()).iter(0).next().is_none());
    check_rtl(&retained);
}

#[test]
fn viewport_policy_reconfiguration_retains_only_compatible_go_work() {
    let first_line = "package main\r\n// 😀\rvar hidden = 1\r\n";
    let source = format!("{first_line}{}", "int value = 123;\r\n".repeat(700));
    let len = source.len();
    let slot = Compartment::new();
    let state = EditorState::with_extensions(
        &source,
        Extension::group([
            slot.of(Extension::default()),
            go_language().viewport_extension(),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    view.set_viewport_geometry(
        Viewport::around(view.state().text(), std::iter::once(0..first_line.len())).unwrap(),
    )
    .unwrap();
    let retained = view.state().clone();
    let first = retained.lr_syntax_tree(GO, 0).unwrap();
    let ticket = view.lr_idle_work(GO).unwrap();
    let stage = view
        .ensure_lr_syntax_tree(GO, len, 30_000)
        .unwrap()
        .unwrap();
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
    assert!(view.run_lr_idle(GO, &ticket, 100).unwrap().is_none());
    assert!(!view.lr_syntax_tree_available(GO, len));
    let current = view.state().lr_syntax_tree(GO, 0).unwrap();
    let stage = view
        .ensure_lr_syntax_tree(GO, len, 30_000)
        .unwrap()
        .unwrap();
    reconfigure(&mut view, "\r\n");
    assert!(Arc::ptr_eq(
        &current,
        &view.state().lr_syntax_tree(GO, 0).unwrap()
    ));
    assert!(view.force_lr_parsing(GO, len, 0).unwrap());
    assert!(Arc::ptr_eq(
        &stage,
        &view.state().lr_syntax_tree(GO, len).unwrap()
    ));
    let comment_end = |tree: &SyntaxTree| {
        tree.root()
            .children()
            .find(|node| node.name() == "LineComment")
            .unwrap()
            .range()
            .end
    };
    assert_eq!(
        comment_end(&first.tree),
        first_line.find("\rvar hidden").unwrap()
    );
    assert_eq!(comment_end(&stage.tree), first_line.rfind("\r\n").unwrap());
    assert!(Arc::ptr_eq(
        &first,
        &retained.lr_syntax_tree(GO, 0).unwrap()
    ));
}
