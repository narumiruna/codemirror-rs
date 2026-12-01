use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Transaction,
    language::lezer::{LrStateExt, SyntaxNode},
    language_data::json_language,
    view::{EditorView, LrViewportExt},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn tree(node: SyntaxNode<'_>) -> Value {
    let children: Vec<_> = node.children().map(tree).collect();
    json!([node.name(), node.range(), children])
}

fn visit(node: SyntaxNode<'_>, depth: &mut Vec<Value>) {
    if depth.len() == 8 {
        return;
    }
    let range = node.range();
    depth.push(json!([node.name(), range.start, range.end]));
    for child in node.children() {
        visit(child, depth);
    }
}

#[test]
fn staged_json_prefix_survives_an_unread_tail_edit() {
    for row in rows().filter(|row| row["pending"].is_null()) {
        let name = row["name"].as_str().unwrap();
        let ending = row["ending"].as_str().unwrap();
        let item = row["item"].as_str().unwrap();
        let opening = row["opening"].as_str().unwrap();
        let insert = row["insert"].as_str().unwrap();
        let strict = row["strict"].as_bool().unwrap();
        let source = format!(
            "{opening}{ending}{}0{ending}]",
            format!("{item}{ending}").repeat(byte(&row["count"]))
        );
        let extension = json_language()
            .configure(Some(strict), None)
            .viewport_extension()
            .unwrap();
        let state = EditorState::with_extensions(&source, extension.clone()).unwrap();
        let mut view = EditorView::<()>::new(state);
        let first = view.json_syntax_tree(0).unwrap();
        let old = view.state().clone();
        assert_eq!(json!(first.tree.root().range().end), row["first"], "{name}");
        let target = byte(&row["target"]);
        let stage = view
            .ensure_json_syntax_tree(target, 20_000)
            .unwrap()
            .unwrap();
        assert_eq!(json!(stage.tree.root().range().end), row["stage"], "{name}");
        assert!(view.json_syntax_tree(target).is_none());
        let at = byte(&row["editAt"]);
        let change = ChangeSet::single(Change::new(at..at, insert)).unwrap();
        view.update(Transaction::new(change), (), |_| (None, ()))
            .unwrap();
        let output = view.json_syntax_tree(0).unwrap();
        assert_eq!(json!(output.parsed_to), row["through"], "{name}");
        assert_eq!(
            json!(output.tree.root().range().end),
            row["published"],
            "{name}"
        );
        let mut depth = Vec::new();
        visit(output.tree.root(), &mut depth);
        assert_eq!(json!(depth), row["depth"], "{name}");
        assert!(Arc::ptr_eq(&old.json_syntax_tree(0).unwrap(), &first));
        assert_eq!(old.text().as_str(), source);
        assert_eq!(
            view.state().text().as_str(),
            format!("{}{insert}{}", &source[..at], &source[at..])
        );
        assert!(!output.complete);

        let current = view.state().text().as_str();
        let end = current.len();
        let mut cold =
            EditorView::<()>::new(EditorState::with_extensions(current, extension).unwrap());
        assert!(cold.force_json_parsing(end, 30_000).unwrap());
        assert!(view.force_json_parsing(end, 30_000).unwrap());
        assert_eq!(
            tree(cold.json_syntax_tree(end).unwrap().tree.root()),
            tree(view.json_syntax_tree(end).unwrap().tree.root()),
            "{name}"
        );

        if strict {
            let change = ChangeSet::single(Change::new(1..1, "!")).unwrap();
            view.update(Transaction::new(change), (), |_| (None, ()))
                .unwrap();
            assert!(view.json_parse_error().is_some(), "{name}: invalid prefix");
            assert!(view.json_syntax_tree(0).is_none(), "{name}: stale tree");
        }
    }
}

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/json_viewport_tail_edit.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn unread_tail_edits_keep_pending_work_even_without_a_ready_stage() {
    for row in rows().filter(|row| row["pending"] == true) {
        let strict = row["strict"].as_bool().unwrap();
        let source = format!("[{}0\n]", "0,\n".repeat(byte(&row["count"])));
        let extension = json_language()
            .configure(Some(strict), None)
            .viewport_extension()
            .unwrap();
        let mut view =
            EditorView::<()>::new(EditorState::with_extensions(&source, extension).unwrap());
        let retained = view.state().clone();
        let first = view.json_syntax_tree(0).unwrap();
        assert_eq!(json!(first.tree.root().range().end), row["first"]);
        let target = byte(&row["target"]);
        let rounds = byte(&row["cursor"]) - first.tree.root().range().end;
        assert!(
            view.ensure_json_syntax_tree(target, rounds)
                .unwrap()
                .is_none()
        );
        assert!(Arc::ptr_eq(&view.json_syntax_tree(0).unwrap(), &first));
        assert!(!view.json_syntax_tree_available(byte(&row["cursor"])));
        let at = byte(&row["editAt"]);
        let change = ChangeSet::single(Change::new(at..at, " ")).unwrap();
        view.update(Transaction::new(change), (), |_| (None, ()))
            .unwrap();
        let published = view.json_syntax_tree(0).unwrap();
        assert_eq!(
            json!(published.parsed_to),
            row["through"],
            "strict={strict}"
        );
        assert_eq!(
            json!(published.tree.root().range().end),
            row["published"],
            "strict={strict}"
        );
        assert!(!published.complete);
        assert!(Arc::ptr_eq(&retained.json_syntax_tree(0).unwrap(), &first));
    }
}

#[test]
fn an_edit_in_token_lookahead_restarts_strict_json() {
    let extension = json_language()
        .configure(Some(true), None)
        .viewport_extension()
        .unwrap();
    let head = format!("[{}", "0,\n".repeat(1_400));
    let number_start = head.len();
    let source = format!("{head}1e+ ]");
    let mut view =
        EditorView::<()>::new(EditorState::with_extensions(&source, extension.clone()).unwrap());
    let stage = view
        .ensure_json_syntax_tree(number_start, 20_000)
        .unwrap()
        .unwrap();
    assert_eq!(stage.tree.root().range().end, number_start + 1);
    let skip = number_start + 3;
    let repair = ChangeSet::single(Change::new(skip..skip + 1, "2")).unwrap();
    view.update(Transaction::new(repair), (), |_| (None, ()))
        .unwrap();
    let current = view.state().text().as_str();
    let end = current.len();
    let mut cold = EditorView::<()>::new(EditorState::with_extensions(current, extension).unwrap());
    assert!(cold.force_json_parsing(end, 20_000).unwrap());
    assert!(view.force_json_parsing(end, 20_000).unwrap());
    assert_eq!(
        tree(cold.json_syntax_tree(end).unwrap().tree.root()),
        tree(view.json_syntax_tree(end).unwrap().tree.root())
    );
}
