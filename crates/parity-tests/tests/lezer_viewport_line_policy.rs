use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{
        BidiIsolateOptions, IndentOptions,
        fold::foldable_in_state,
        get_indentation,
        lezer::{
            FOLD, INDENT, ISOLATE, Isolation, LrFoldCallback, LrIndentStrategy, LrStateExt,
            SyntaxTree,
        },
        lezer_grammar::viewport_bidi_isolate_marks,
    },
    language_data::{
        LezerLanguage, NativeLanguage, NativeSyntax, attached_language_snapshot, lezer_language,
    },
    view::{EditorView, LrViewportExt, Viewport},
};
use serde_json::{Value, json};

const LEZER: NativeLanguage = NativeLanguage::LezerGrammar;

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lezer_viewport_line_policy.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn language(strict: bool, custom: bool) -> LezerLanguage {
    let lang = lezer_language().configure(Some(strict), None);
    if !custom {
        return lang;
    }
    let indent: LrIndentStrategy = Arc::new(|ctx| {
        let at = ctx.node().range().start;
        assert_eq!(ctx.state()?.text().slice(at..at + 1), Some("{"));
        Some(ctx.base_indent()? + 7)
    });
    let fold: LrFoldCallback = Arc::new(|node, _| {
        let start = node.children().next()?.range().end;
        let end = node.children().last()?.range().start;
        (start < end).then_some(start..end)
    });
    lang.with_node_props(&[
        ISOLATE.add(|row| row.is("Literal").then_some(Some(Isolation::Auto))),
        INDENT.add(move |row| row.is("Body").then(|| Some(indent.clone()))),
        FOLD.add(move |row| row.is("Body").then(|| Some(fold.clone()))),
    ])
}

fn policy(separator: Option<&str>) -> Extension {
    separator.map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()))
}

fn lr_rows(tree: &SyntaxTree) -> Value {
    let mut rows = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            node.range().start,
            node.range().end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn sync_rows(state: &EditorState) -> Value {
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::LezerGrammar(doc) = snapshot.syntax() else {
        unreachable!()
    };
    let mut rows = Vec::new();
    let mut pending = vec![(0, doc.root())];
    while let Some((depth, node)) = pending.pop() {
        rows.push(json!([
            depth,
            node.node_type().unwrap().term(),
            node.kind().name(),
            node.range().start,
            node.range().end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn check_services(state: &EditorState, expected: &Value, viewport: bool, label: &str) {
    let view = Viewport::complete(state.text());
    let options = BidiIsolateOptions {
        always_isolate: true,
        ..Default::default()
    };
    let marks = if viewport {
        viewport_bidi_isolate_marks(state, &view, options).unwrap()
    } else {
        let snapshot = attached_language_snapshot(state).unwrap();
        let NativeSyntax::LezerGrammar(doc) = snapshot.syntax() else {
            unreachable!()
        };
        doc.bidi_isolate_marks(&view, options).unwrap()
    };
    let ranges: Vec<_> = marks
        .iter(0)
        .map(|mark| {
            assert_eq!(mark.value.class(), "cm-iso");
            assert_eq!(mark.value.bidi_direction(), None);
            [mark.from, mark.to]
        })
        .collect();
    assert_eq!(json!(ranges), expected["marks"], "{label}: marks");
    for line in expected["lines"].as_array().unwrap() {
        let (from, to, indent, fold): (usize, usize, Option<usize>, Option<[usize; 2]>) =
            serde_json::from_value(line.clone()).unwrap();
        assert_eq!(
            get_indentation(state, from, IndentOptions::default(), None).unwrap(),
            indent,
            "{label}: indent at {from}"
        );
        assert_eq!(
            foldable_in_state(state, from, to).map(|r| [r.start, r.end]),
            fold,
            "{label}: fold at {from}"
        );
    }
}

fn cases(viewport: bool, services: bool) {
    for row in rows() {
        let source = row["source"].as_str().unwrap();
        let separator = row["separator"].as_str();
        let custom = row["custom"].as_bool().unwrap();
        for strict in [false, true] {
            let parser = language(strict, custom);
            assert_eq!(
                lr_rows(&parser.parse(source).unwrap()),
                row["raw"],
                "raw: {}",
                row["name"]
            );
            let hel = if viewport {
                parser.viewport_extension().unwrap()
            } else {
                parser.extension()
            };
            let state =
                EditorState::with_extensions(source, Extension::group([hel, policy(separator)]))
                    .unwrap();
            let mut view = EditorView::<()>::new(state);
            let label = format!(
                "{} {separator:?} strict={strict}, custom={custom}",
                row["name"]
            );
            let check = |view: &mut EditorView<()>, text: &str, expected: &Value| {
                if viewport {
                    assert!(view.force_lr_parsing(LEZER, text.len(), 8192).unwrap());
                    let syntax = view.state().lezer_syntax_tree(text.len()).unwrap();
                    assert_eq!(lr_rows(&syntax.tree), expected["nodes"], "{label}: nodes");
                } else {
                    assert_eq!(sync_rows(view.state()), expected["nodes"], "{label}: nodes");
                }
                assert_eq!(
                    view.state().text().as_str(),
                    text,
                    "{label}: original bytes"
                );
                if services {
                    check_services(view.state(), expected, viewport, &label);
                }
            };
            check(&mut view, source, &row["before"]);
            let retained = view.state().clone();
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(row["edit"].clone()).unwrap();
            view.update(
                Transaction::new(ChangeSet::single(Change::new(from..to, &insert)).unwrap()),
                (),
                |_| (None, ()),
            )
            .unwrap();
            check(&mut view, row["edited"].as_str().unwrap(), &row["after"]);
            assert_eq!(retained.text().as_str(), source);
            if services {
                check_services(&retained, &row["before"], viewport, "retained");
            }
        }
    }
}

#[test]
fn synchronous_lezer_grammar_is_a_line_policy_control() {
    cases(false, true);
}

#[test]
fn viewport_lezer_grammar_uses_the_effective_line_policy() {
    cases(true, false);
}

#[test]
fn viewport_lezer_grammar_supplies_stock_and_configured_editor_services() {
    cases(true, true);
}

#[test]
fn a_lezer_line_policy_change_invalidates_incompatible_viewport_work() {
    let source = format!(
        "@top Main {{\r\n  // 😀\r  \"hidden\"\r\n{}}}",
        "  \"x\"\r\n".repeat(600)
    );
    let len = source.len();
    let slot = Compartment::new();
    let state = EditorState::with_extensions(
        &source,
        Extension::group([
            slot.of(Extension::default()),
            language(false, true).viewport_extension().unwrap(),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    view.set_viewport_geometry(
        Viewport::around(view.state().text(), std::iter::once(0..48)).unwrap(),
    )
    .unwrap();
    let retained = view.state().clone();
    let initial = retained.lezer_syntax_tree(0).unwrap();
    let ticket = view.lr_idle_work(LEZER).unwrap();
    let old_stage = view
        .ensure_lr_syntax_tree(LEZER, len, 32_000)
        .unwrap()
        .unwrap();
    assert!(old_stage.complete && !initial.complete);
    let tail_marks = |state: &EditorState| {
        let viewport = Viewport::around(state.text(), std::iter::once(len - 20..len)).unwrap();
        let options = BidiIsolateOptions {
            always_isolate: true,
            ..Default::default()
        };
        viewport_bidi_isolate_marks(state, &viewport, options).unwrap()
    };
    assert!(tail_marks(view.state()).is_empty());
    let reconfigure = |view: &mut EditorView<()>, sep| {
        view.update(
            Transaction::default().with_effects([slot.reconfigure(policy(Some(sep)))]),
            (),
            |_| (None, ()),
        )
        .unwrap();
    };
    reconfigure(&mut view, "||");
    assert!(view.run_lr_idle(LEZER, &ticket, 32_000).unwrap().is_none());
    assert!(!view.lr_syntax_tree_available(LEZER, len));
    let current = view.state().lezer_syntax_tree(0).unwrap();
    assert!(!Arc::ptr_eq(&initial, &current));
    let stage = view
        .ensure_lr_syntax_tree(LEZER, len, 32_000)
        .unwrap()
        .unwrap();
    reconfigure(&mut view, "\r\n");
    assert!(Arc::ptr_eq(
        &current,
        &view.state().lezer_syntax_tree(0).unwrap()
    ));
    assert!(view.force_lr_parsing(LEZER, len, 0).unwrap());
    assert!(Arc::ptr_eq(
        &stage,
        &view.state().lezer_syntax_tree(len).unwrap()
    ));
    assert!(Arc::ptr_eq(
        &initial,
        &retained.lezer_syntax_tree(0).unwrap()
    ));
    assert!(!tail_marks(view.state()).is_empty());
    assert!(tail_marks(&retained).is_empty());
    assert_eq!(view.state().text(), retained.text());
}
