use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{lezer::SyntaxNode, wast::WastStateExt},
    language_data::wast_language,
    view::{EditorView, WastViewportExt},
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
    if depth.len() == 12 {
        return;
    }
    let range = node.range();
    depth.push(json!([node.name(), range.start, range.end]));
    for child in node.children() {
        visit(child, depth);
    }
}

#[test]
fn staged_wast_prefix_survives_an_unread_tail_edit() {
    for row in rows() {
        let name = row["name"].as_str().unwrap();
        let ending = row["ending"].as_str().unwrap();
        let item = row["item"].as_str().unwrap();
        let opening = row["opening"].as_str().unwrap();
        let insert = " ";
        let strict = row["strict"].as_bool().unwrap();
        let source = format!(
            "{opening}{ending}{})",
            format!("{item}{ending}").repeat(byte(&row["count"]))
        );
        let parser = wast_language()
            .configure(Some(strict), None)
            .viewport_extension()
            .unwrap();
        let separator = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.to_owned()));
        let extension = Extension::group([parser, separator]);
        let state = EditorState::with_extensions(&source, extension.clone()).unwrap();
        let mut view = EditorView::<()>::new(state);
        let first = view.wast_syntax_tree(0).unwrap();
        let old = view.state().clone();
        assert_eq!(json!(first.tree.root().range().end), row["first"], "{name}");
        let target = byte(&row["target"]);
        let stage = view
            .ensure_wast_syntax_tree(target, 20_000)
            .unwrap()
            .unwrap();
        assert_eq!(json!(stage.tree.root().range().end), row["stage"], "{name}");
        assert!(view.wast_syntax_tree(target).is_none());
        let at = byte(&row["editAt"]);
        let change = ChangeSet::single(Change::new(at..at, insert)).unwrap();
        view.update(Transaction::new(change), (), |_| (None, ()))
            .unwrap();
        let output = view.wast_syntax_tree(0).unwrap();
        assert_eq!(json!(output.parsed_to), row["through"], "{name}");
        assert_eq!(
            json!(output.tree.root().range().end),
            row["published"],
            "{name}"
        );
        let mut depth = Vec::new();
        visit(output.tree.root(), &mut depth);
        assert_eq!(json!(depth), row["depth"], "{name}");
        assert!(Arc::ptr_eq(&old.wast_syntax_tree(0).unwrap(), &first));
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
        assert!(cold.force_wast_parsing(end, 30_000).unwrap());
        assert!(view.force_wast_parsing(end, 30_000).unwrap());
        assert_eq!(
            tree(cold.wast_syntax_tree(end).unwrap().tree.root()),
            tree(view.wast_syntax_tree(end).unwrap().tree.root()),
            "{name}"
        );

        if strict {
            let change = ChangeSet::single(Change::new(1..1, "!")).unwrap();
            view.update(Transaction::new(change), (), |_| (None, ()))
                .unwrap();
            assert!(view.wast_parse_error().is_some(), "{name}: invalid prefix");
            assert!(view.wast_syntax_tree(0).is_none(), "{name}: stale tree");
        }
    }
}

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/wast_viewport_tail_edit.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}
