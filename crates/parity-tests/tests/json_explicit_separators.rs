use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{
        IndentOptions, get_indentation,
        lezer::{INDENT, LrIndentStrategy, SyntaxNode},
    },
    language_data::{NativeSyntax, attached_language_snapshot, json_extension, json_language},
    view::{EditorView, LrViewportExt, Viewport},
};
use serde_json::{Value, json};

fn verify(state: &EditorState, expected: &Value, label: &str) {
    assert_eq!(json!(state.text().as_str()), expected["raw"], "{label}");
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Json(doc) = snapshot.syntax() else {
        panic!("expected attached JSON")
    };
    verify_indent(state, expected, label);
    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| {
            let range = node.range();
            json!([node.kind().name(), range.start, range.end])
        })
        .collect();
    assert_eq!(json!(nodes), expected["nodes"], "{label}, syntax tree");
}

fn verify_indent(state: &EditorState, expected: &Value, label: &str) {
    for row in expected["indent"].as_array().unwrap() {
        let offset = usize::try_from(row[0].as_u64().unwrap()).unwrap();
        let observed = get_indentation(state, offset, IndentOptions::default(), None).unwrap();
        assert_eq!(
            json!(observed),
            row[1],
            "{label}, indentation at byte {offset}"
        );
    }
}

#[test]
fn synchronous_json_keeps_literal_carriage_returns_with_an_explicit_separator() {
    for line in include_str!("fixtures/json_explicit_separators.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let label = row["name"].as_str().unwrap();
        for strict in [false, true] {
            if strict && label.contains("malformed") {
                continue;
            }
            let policy = row["separator"]
                .as_str()
                .map_or_else(Extension::default, |separator| {
                    LINE_SEPARATOR.of(separator.to_owned())
                });
            let mut state = EditorState::with_extensions(
                row["before"]["raw"].as_str().unwrap(),
                Extension::group([
                    policy,
                    json_language().configure(Some(strict), None).extension(),
                ]),
            )
            .unwrap();
            verify(&state, &row["before"], label);
            if !row["edit"].is_null() {
                let (a, b, insert): (usize, usize, String) =
                    serde_json::from_value(row["edit"].clone()).unwrap();
                let changes = ChangeSet::single(Change::new(a..b, insert)).unwrap();
                state.update(Transaction::new(changes)).unwrap();
                verify(&state, &row["after"], label);
            }
        }
    }
}

#[test]
fn native_separator_policy_reconfiguration_rebuilds_only_the_current_snapshot() {
    let raw = "  {\r      \"x\": [\n0\n]}";
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        raw,
        Extension::group([slot.of(Extension::default()), json_extension()]),
    )
    .unwrap();
    let first = attached_language_snapshot(&state).unwrap();
    assert_eq!(
        get_indentation(&state, 17, IndentOptions::default(), None).unwrap(),
        Some(8)
    );
    state
        .update(
            Transaction::default()
                .with_effects([slot.reconfigure(LINE_SEPARATOR.of("||".to_owned()))]),
        )
        .unwrap();
    let second = attached_language_snapshot(&state).unwrap();
    assert_eq!(
        get_indentation(&state, 17, IndentOptions::default(), None).unwrap(),
        Some(4)
    );
    let (NativeSyntax::Json(old), NativeSyntax::Json(current)) = (first.syntax(), second.syntax())
    else {
        panic!("expected JSON syntax snapshots");
    };
    assert_eq!(old.text().as_str(), raw);
    assert_eq!(current.text().as_str(), raw);
    assert_eq!(old.syntax_lines().as_str(), raw.replace('\r', "\n"));
    assert_eq!(current.syntax_lines().as_str(), raw);
}

#[test]
fn json_viewport_indentation_uses_only_its_published_tree_and_line_policy() {
    for line in include_str!("fixtures/json_explicit_separators.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let label = row["name"].as_str().unwrap();
        let policy = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |separator| {
                LINE_SEPARATOR.of(separator.to_owned())
            });
        let state = EditorState::with_extensions(
            row["before"]["raw"].as_str().unwrap(),
            Extension::group([policy, json_language().viewport_extension().unwrap()]),
        )
        .unwrap();
        let mut view = EditorView::<()>::new(state);
        verify_viewport(&view, &row["before"], label);
        if let Ok((a, b, insert)) =
            serde_json::from_value::<(usize, usize, String)>(row["edit"].clone())
        {
            let changes = ChangeSet::single(Change::new(a..b, insert)).unwrap();
            view.update(Transaction::new(changes), (), |_| (None, ()))
                .unwrap();
            verify_viewport(&view, &row["after"], label);
        }
    }
}

fn verify_viewport(view: &EditorView<()>, expected: &Value, label: &str) {
    let state = view.state();
    assert_eq!(json!(state.text().as_str()), expected["raw"], "{label}");
    assert!(attached_language_snapshot(state).is_none());
    let output = view
        .json_syntax_tree(state.text().len())
        .expect("full published tree for small input");
    fn visit(node: SyntaxNode<'_>, nodes: &mut Vec<Value>) {
        let range = node.range();
        nodes.push(json!([node.name(), range.start, range.end]));
        for child in node.children() {
            visit(child, nodes);
        }
    }
    let mut nodes = Vec::new();
    visit(output.tree.root(), &mut nodes);
    assert_eq!(json!(nodes), expected["nodes"], "{label}");
    verify_indent(state, expected, label);
}

#[test]
fn json_policy_change_replaces_viewport_jobs_with_no_stale_publication() {
    let raw = format!("  {{\r      \"x\": [\n{}0\n]}}", "0,\n".repeat(2_000));
    let slot = Compartment::new();
    let state = EditorState::with_extensions(
        &raw,
        Extension::group([
            slot.of(Extension::default()),
            json_language().viewport_extension().unwrap(),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let viewport = Viewport::around(view.state().text(), std::iter::once(0..17)).unwrap();
    view.set_viewport_geometry(viewport).unwrap();
    let query = |view: &EditorView<()>| {
        get_indentation(view.state(), 17, IndentOptions::default(), None).unwrap()
    };
    let ticket = view.json_idle_work().unwrap();
    let previous = view.state().clone();
    let old_tree = view.json_syntax_tree(17).unwrap();
    assert_eq!(query(&view), Some(8));
    assert_eq!(
        get_indentation(view.state(), raw.len() - 2, IndentOptions::default(), None).unwrap(),
        None
    );
    view.update(
        Transaction::default().with_effects([slot.reconfigure(LINE_SEPARATOR.of("||".to_owned()))]),
        (),
        |_| (None, ()),
    )
    .unwrap();
    let new_tree = view.json_syntax_tree(17).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&new_tree, &old_tree));
    assert_eq!(view.run_json_idle(&ticket, 200), Ok(None));
    assert_eq!(query(&view), Some(4));
    assert_eq!(
        get_indentation(&previous, 17, IndentOptions::default(), None).unwrap(),
        Some(8)
    );
    assert_eq!(view.state().text().as_str(), raw);

    let end = raw.len();
    assert!(
        view.ensure_json_syntax_tree(end, 200_000)
            .unwrap()
            .unwrap()
            .complete
    );
    let query_close = |view: &EditorView<()>| {
        get_indentation(view.state(), end - 2, IndentOptions::default(), None).unwrap()
    };
    assert_eq!(query_close(&view), None);
    assert!(view.force_json_parsing(end, 0).unwrap());
    assert_eq!(query_close(&view), Some(2));
}

#[test]
fn viewport_indentation_retains_configured_rows_and_source_offsets() {
    const RAW: &str = "  {\r      \"x\": [\r\n0\r\n]}";
    let rule: LrIndentStrategy = Arc::new(|context| {
        assert_eq!(context.node().range(), 15..22);
        assert_eq!(context.line_context().text().as_str(), RAW);
        assert_eq!(context.state().unwrap().text().as_str(), RAW);
        Some(9)
    });
    let json = json_language().with_node_props(&[
        INDENT.add(move |row| (row.name() == "Array").then(|| Some(rule.clone())))
    ]);
    let state = EditorState::with_extensions(
        RAW,
        Extension::group([
            LINE_SEPARATOR.of("||".to_owned()),
            json.viewport_extension().unwrap(),
        ]),
    )
    .unwrap();
    let view = EditorView::<()>::new(state);
    assert_eq!(
        get_indentation(view.state(), 18, IndentOptions::default(), None).unwrap(),
        Some(9)
    );
}
