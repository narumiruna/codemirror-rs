use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{IndentOptions, get_indentation, lezer::SyntaxNode, wast::WastStateExt},
    language_data::wast_language,
    view::{EditorView, Viewport, WastViewportExt},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn check(view: &EditorView<()>, expected: &Value, name: &str) {
    let raw = expected["source"].as_str().unwrap();
    assert_eq!(view.state().text().as_str(), raw);
    let output = view.wast_syntax_tree(raw.len()).unwrap();
    assert!(output.complete);
    let mut actual = Vec::new();
    fn walk(node: SyntaxNode<'_>, actual: &mut Vec<Value>) {
        let range = node.range();
        actual.push(json!([node.name(), range.start, range.end]));
        for child in node.children() {
            walk(child, actual);
        }
    }
    walk(output.tree.root(), &mut actual);
    assert_eq!(json!(actual), expected["nodes"], "{name}");
    for line in expected["lines"].as_array().unwrap() {
        let at = byte(&line[0]);
        let indentation =
            get_indentation(view.state(), at, IndentOptions::default(), None).unwrap();
        assert_eq!(json!(indentation), line[2], "{name}: indent at {at}");
    }
}

#[test]
fn wast_viewport_uses_the_configured_line_policy_and_published_indentation() {
    for line in include_str!("fixtures/wast_explicit_separator.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let raw = row["before"]["source"].as_str().unwrap();
        let name = row["name"].as_str().unwrap();
        for strict in [false, true] {
            let extension = wast_language()
                .configure(Some(strict), None)
                .viewport_extension()
                .unwrap();
            let policy = row["separator"]
                .as_str()
                .map_or_else(Extension::default, |s| LINE_SEPARATOR.of(s.to_owned()));
            let state =
                EditorState::with_extensions(raw, Extension::group([extension, policy])).unwrap();
            let mut view = EditorView::<()>::new(state);
            let retained = view.state().clone();
            let first = view.wast_syntax_tree(raw.len()).unwrap();
            check(&view, &row["before"], name);
            let edit = &row["change"];
            let changes = ChangeSet::single(Change::new(
                byte(&edit[0])..byte(&edit[1]),
                edit[2].as_str().unwrap(),
            ))
            .unwrap();
            view.update(Transaction::new(changes), (), |_| (None, ()))
                .unwrap();
            check(&view, &row["after"], name);
            assert!(Arc::ptr_eq(
                &retained.wast_syntax_tree(raw.len()).unwrap(),
                &first
            ));
        }
    }
}

#[test]
fn switching_wast_policy_replaces_jobs_stages_and_tickets() {
    let raw = format!(
        "(module ;; 😀\r i32.const 0\r\n{}  (func)\r\n)",
        "  (func)\r\n".repeat(1_000)
    );
    let policy = Compartment::new();
    let state = EditorState::with_extensions(
        &raw,
        Extension::group([
            wast_language().viewport_extension().unwrap(),
            policy.of(Extension::default()),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    view.set_viewport_geometry(
        Viewport::around(view.state().text(), std::iter::once(0..11)).unwrap(),
    )
    .unwrap();
    let first = view.wast_syntax_tree(0).unwrap();
    let retained = view.state().clone();
    let ticket = view.wast_idle_work().unwrap();
    let end = raw.len();
    assert!(
        view.ensure_wast_syntax_tree(end, 30_000)
            .unwrap()
            .unwrap()
            .complete
    );
    view.update(
        Transaction::default().with_effects([policy.reconfigure(LINE_SEPARATOR.of("\r\n".into()))]),
        (),
        |_| (None, ()),
    )
    .unwrap();
    let next = view.wast_syntax_tree(0).unwrap();
    assert!(!Arc::ptr_eq(&first, &next));
    assert!(Arc::ptr_eq(&first, &retained.wast_syntax_tree(0).unwrap()));
    assert_eq!(view.run_wast_idle(&ticket, 1_000).unwrap(), None);
    assert!(!view.wast_syntax_tree_available(end));
    view.update(
        Transaction::default().with_effects([policy.reconfigure(LINE_SEPARATOR.of("||".into()))]),
        (),
        |_| (None, ()),
    )
    .unwrap();
    assert!(Arc::ptr_eq(&next, &view.wast_syntax_tree(0).unwrap()));
    let ticket = view.wast_idle_work().unwrap();
    view.update(
        Transaction::default().with_effects([policy.reconfigure(LINE_SEPARATOR.of("\n".into()))]),
        (),
        |_| (None, ()),
    )
    .unwrap();
    assert!(!Arc::ptr_eq(&next, &view.wast_syntax_tree(0).unwrap()));
    assert_eq!(view.run_wast_idle(&ticket, 1_000).unwrap(), None);
    assert_eq!(view.state().text().as_str(), raw);
    let query = |view: &EditorView<()>| {
        get_indentation(view.state(), end - 1, IndentOptions::default(), None).unwrap()
    };
    assert_eq!(query(&view), None);
    assert!(
        view.ensure_wast_syntax_tree(end, 30_000)
            .unwrap()
            .unwrap()
            .complete
    );
    assert_eq!(query(&view), None);
    assert!(view.force_wast_parsing(end, 0).unwrap());
    assert_eq!(query(&view), Some(0));
    let split = raw.find("\r\n").unwrap() + 1;
    assert_eq!(
        get_indentation(view.state(), split, IndentOptions::default(), None).unwrap(),
        None
    );
}
