use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{
        IndentOptions,
        fold::{fold_service, foldable_in_state},
        get_indentation,
        java::JavaTop,
        lezer::{FOLD, LrFoldCallback, LrStateExt, SyntaxTree},
    },
    language_data::{NativeLanguage, java_language},
    view::{EditorView, LrViewportExt, Viewport},
};
use serde_json::{Value, json};

const JAVA: NativeLanguage = NativeLanguage::Java;

fn check_nodes(tree: &SyntaxTree, expected: &Value, context: &str) {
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
    assert_eq!(json!(nodes), expected["nodes"], "{context}");
}

fn check_services(state: &EditorState, expected: &Value, context: &str) {
    for row in expected["lines"].as_array().unwrap() {
        let (start, end, indent, fold): (usize, usize, Option<usize>, Option<[usize; 2]>) =
            serde_json::from_value(row.clone()).unwrap();
        assert_eq!(
            get_indentation(state, start, IndentOptions::default(), None).unwrap(),
            indent,
            "indent {context} at {start}"
        );
        assert_eq!(
            foldable_in_state(state, start, end).map(|range| [range.start, range.end]),
            fold,
            "fold {context} at {start}"
        );
    }
}

#[test]
fn java_viewport_publishes_trees_using_the_explicit_line_policy() {
    for line in include_str!("fixtures/java_explicit_separator.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let top = match row["top"].as_str().unwrap() {
            "Program" => JavaTop::Program,
            "ClassContent" => JavaTop::ClassContent,
            name => panic!("unexpected Java top rule {name}"),
        };
        let source = row["source"].as_str().unwrap();
        let separator = row["separator"].as_str();
        let policy =
            separator.map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()));
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        for strict in [false, true] {
            let context = format!("{} {separator:?} strict={strict}", row["name"]);
            let state = EditorState::with_extensions(
                source,
                Extension::group([
                    policy.clone(),
                    java_language()
                        .configure(Some(top), Some(strict), None)
                        .viewport_extension(),
                ]),
            )
            .unwrap();
            let mut view = EditorView::<()>::new(state);
            let first = view.lr_syntax_tree(JAVA, source.len()).unwrap();
            assert!(first.complete);
            check_nodes(&first.tree, &row["before"], &context);
            check_services(view.state(), &row["before"], &context);
            let retained = view.state().clone();
            let changes = ChangeSet::single(Change::new(from..to, insert.as_str())).unwrap();
            view.update(Transaction::new(changes), (), |_| (None, ()))
                .unwrap();
            let edited = row["edited"].as_str().unwrap();
            assert_eq!(view.state().text().as_str(), edited);
            let second = view.lr_syntax_tree(JAVA, edited.len()).unwrap();
            assert!(second.complete);
            check_nodes(&second.tree, &row["after"], &context);
            check_services(view.state(), &row["after"], &context);
            check_services(&retained, &row["before"], &context);
            assert!(Arc::ptr_eq(
                &first,
                &retained.lr_syntax_tree(JAVA, source.len()).unwrap()
            ));
        }
    }
}

#[test]
fn java_viewport_folds_use_published_rows_and_editor_service_precedence() {
    for line in include_str!("fixtures/java_viewport_fold_props.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let props = match mode {
            "replace" => {
                let rule: LrFoldCallback = Arc::new(|node, state| {
                    let range = node.range();
                    assert_eq!(state.text().slice(range.start..range.start + 1), Some("{"));
                    assert_eq!(state.text().slice(range.end - 1..range.end), Some("}"));
                    let inner = node.fold_inside()?;
                    Some(inner.start - 1..inner.end + 1)
                });
                vec![FOLD.add(move |row| row.is("ClassBody").then(|| Some(rule.clone())))]
            }
            "remove" => vec![
                FOLD.add(|row| (row.is("ClassBody") || row.is("BlockComment")).then_some(None)),
            ],
            _ => Vec::new(),
        };
        let service = if mode == "service" {
            fold_service(|state, from, to| (from == 0).then_some(to..state.text().len()))
        } else {
            Extension::default()
        };
        let state = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            Extension::group([
                java_language().with_node_props(&props).viewport_extension(),
                LINE_SEPARATOR.of("\r\n".into()),
                service,
            ]),
        )
        .unwrap();
        let mut view = EditorView::<()>::new(state);
        let check = |state: &EditorState, key: &str| {
            for sample in row[key].as_array().unwrap() {
                let (start, end, fold): (usize, usize, Option<[usize; 2]>) =
                    serde_json::from_value(sample.clone()).unwrap();
                assert_eq!(
                    foldable_in_state(state, start, end).map(|range| [range.start, range.end]),
                    fold,
                    "{mode} {key}: {start}..{end}"
                );
            }
        };
        check(view.state(), "before");
        let saved = view.state().clone();
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        let changes = ChangeSet::single(Change::new(from..to, insert.as_str())).unwrap();
        view.update(Transaction::new(changes), (), |_| (None, ()))
            .unwrap();
        assert_eq!(view.state().text().as_str(), row["edited"]);
        check(view.state(), "after");
        check(&saved, "before");
    }
}

#[test]
fn java_viewport_drops_staged_work_only_when_the_line_policy_changes() {
    let source = format!(
        "// 😀\rclass Hidden {{}}\r\n{}class Last {{\r\n  int value;\r\n}}",
        "class Live { int value; }\r\n".repeat(430)
    );
    let slot = Compartment::new();
    let state = EditorState::with_extensions(
        &source,
        Extension::group([
            slot.of(Extension::default()),
            java_language().viewport_extension(),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let len = source.len();
    view.set_viewport_geometry(
        Viewport::around(view.state().text(), std::iter::once(0..9)).unwrap(),
    )
    .unwrap();
    let first = view.lr_syntax_tree(JAVA, 0).unwrap();
    let old = view.state().clone();
    let ticket = view.lr_idle_work(JAVA).unwrap();
    let staged = view
        .ensure_lr_syntax_tree(JAVA, len, 30_000)
        .unwrap()
        .unwrap();
    assert!(staged.complete);
    assert!(!first.complete);
    let reconfigure = |view: &mut EditorView<()>, separator: &str| {
        view.update(
            Transaction::default()
                .with_effects([slot.reconfigure(LINE_SEPARATOR.of(separator.into()))]),
            (),
            |_| (None, ()),
        )
        .unwrap();
    };
    reconfigure(&mut view, "||");
    assert_eq!(view.state().text().as_str(), source);
    assert!(!view.lr_syntax_tree_available(JAVA, len));
    assert!(view.run_lr_idle(JAVA, &ticket, 30_000).unwrap().is_none());
    let new = view.lr_syntax_tree(JAVA, 0).unwrap();
    assert!(!Arc::ptr_eq(&new, &first));
    let comment_end = |tree: &SyntaxTree| tree.root().children().next().unwrap().range().end;
    assert_eq!(comment_end(&new.tree), source.find("\r\n").unwrap());
    assert_eq!(comment_end(&first.tree), source.find('\r').unwrap());
    assert!(Arc::ptr_eq(&first, &old.lr_syntax_tree(JAVA, 0).unwrap()));
    let explicit = view
        .ensure_lr_syntax_tree(JAVA, len, 30_000)
        .unwrap()
        .unwrap();
    reconfigure(&mut view, "\n");
    assert!(Arc::ptr_eq(&new, &view.lr_syntax_tree(JAVA, 0).unwrap()));
    assert!(view.lr_syntax_tree_available(JAVA, len));
    let tail = source.rfind("class Last").unwrap();
    let opening_end = tail + "class Last {".len();
    let member_start = opening_end + 2;
    let indent = |view: &EditorView<()>, at| {
        get_indentation(view.state(), at, IndentOptions::default(), None).unwrap()
    };
    assert_eq!(indent(&view, member_start), None);
    assert_eq!(foldable_in_state(view.state(), tail, opening_end), None);
    assert!(view.force_lr_parsing(JAVA, len, 0).unwrap());
    assert_eq!(indent(&view, member_start), Some(2));
    assert_eq!(indent(&view, opening_end + 1), None);
    assert_eq!(
        foldable_in_state(view.state(), tail, opening_end),
        Some(opening_end..len - 1)
    );
    assert_eq!(foldable_in_state(view.state(), tail, opening_end + 1), None);
    assert!(Arc::ptr_eq(
        &explicit,
        &view.lr_syntax_tree(JAVA, len).unwrap()
    ));
}
