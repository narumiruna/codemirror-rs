use codemirror_languages::{
    language::{go::GoDocument, lezer::SyntaxTree},
    language_data::{
        NativeLanguage, NativeSyntax, attached_language_snapshot, go_language,
        viewport::LrViewportExt,
    },
};
use codemirror_state::{
    Change, ChangeSet, ConfigurationError, EditError, EditorState, Transaction,
};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};
use std::ops::Range;

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/go_body_edits.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
}
fn n(v: &Value) -> usize {
    serde_json::from_value(v.clone()).unwrap()
}
fn input(r: &Value) -> String {
    r["template"]
        .as_str()
        .unwrap()
        .replace("PAD", &"x".repeat(n(&r["pad"])))
        .replace('\n', "\r\n")
}
// Offsets in the pin count one unit per stored break and two per astral scalar.
fn byte_map(s: &str) -> Vec<usize> {
    let mut map = vec![0];
    let mut it = s.char_indices().peekable();
    while let Some((at, c)) = it.next() {
        let mut end = at + c.len_utf8();
        if c == '\r' && it.next_if(|(_, c)| *c == '\n').is_some() {
            end += 1;
        }
        if c.len_utf16() == 2 {
            map.push(at);
        }
        map.push(end);
    }
    map
}
fn changes(s: &str, rows: &[Value]) -> ChangeSet {
    let map = byte_map(s);
    ChangeSet::new(
        rows.iter()
            .map(|c| {
                Change::new(
                    map[n(&c["from"])]..map[n(&c["to"])],
                    c["insert"].as_str().unwrap(),
                )
            })
            .collect(),
    )
    .unwrap()
}
fn summary(rows: impl Iterator<Item = (usize, u16, Range<usize>)>, map: &[usize]) -> Value {
    let (mut count, mut errors, mut hash) = (0, 0, 2166136261u32);
    for (d, t, r) in rows {
        count += 1;
        errors += usize::from(t == 0);
        for v in [
            d,
            usize::from(t),
            map.partition_point(|&b| b < r.start),
            map.partition_point(|&b| b < r.end),
        ] {
            hash = (hash ^ v as u32).wrapping_mul(16777619);
        }
        assert!(map.binary_search(&r.start).is_ok() && map.binary_search(&r.end).is_ok());
    }
    json!([count, errors, hash])
}
fn doc_summary(doc: &GoDocument) -> Value {
    let mut todo = vec![(0, doc.root())];
    summary(
        std::iter::from_fn(|| {
            let (d, n) = todo.pop()?;
            todo.extend(n.children().rev().map(|c| (d + 1, c)));
            Some((d, n.term(), n.range()))
        }),
        &byte_map(doc.text().as_str()),
    )
}
fn tree_summary(tree: &SyntaxTree, s: &str) -> Value {
    let mut todo = vec![(0, tree.root())];
    summary(
        std::iter::from_fn(|| {
            let (d, n) = todo.pop()?;
            todo.extend(n.children().rev().map(|c| (d + 1, c)));
            Some((d, n.term(), n.range()))
        }),
        &byte_map(s),
    )
}
fn blocks(tree: &SyntaxTree) -> Vec<codemirror_syntax::SyntaxNode<'_>> {
    let mut todo = vec![tree.raw().root()];
    let mut found = vec![];
    while let Some(n) = todo.pop() {
        if n.name() == "Block" {
            found.push(n);
        }
        todo.extend(n.children().rev());
    }
    found
}
fn check_direct(state: &EditorState, pin: &Value) {
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Go(doc) = snapshot.syntax() else {
        panic!("Go syntax")
    };
    assert_eq!(doc_summary(doc), *pin);
}
#[test]
fn byte_attachments_project_warm_go_trees_and_strict_errors() {
    for r in rows() {
        let doc = input(&r);
        let edits = changes(&doc, r["changes"].as_array().unwrap());
        for strict in [false, true] {
            let language = go_language().configure(Some(strict), None);
            let mut state = EditorState::with_extensions(&doc, language.extension()).unwrap();
            let retained = state.clone();
            let result = state.update(Transaction::new(edits.clone()));
            if strict && !r["strictError"].is_null() {
                let EditError::Configuration(ConfigurationError::StrictSyntax(
                    codemirror_syntax::ParseError::UnexpectedToken { offset, .. },
                )) = result.unwrap_err()
                else {
                    panic!("strict error")
                };
                let mut next = state.text().clone();
                edits.apply_to(&mut next).unwrap();
                assert_eq!(offset, byte_map(next.as_str())[n(&r["strictError"])]);
                check_direct(&state, &r["before"]);
            } else {
                result.unwrap();
                check_direct(&state, &r["tree"]);
            }
            check_direct(&retained, &r["before"]);
        }
    }
}
#[test]
fn many_short_byte_declarations_keep_the_existing_prefix_counter() {
    let mut source = (0..400)
        .map(|i| format!("var prefix{i} = {i}\r\n"))
        .collect::<String>();
    source.push_str("func tiny() { }\r\nvar final = 42\r\n");
    let doc = GoDocument::parse(codemirror_state::Text::new(&source));
    let at = source.rfind("42").unwrap();
    let edit = ChangeSet::single(Change::new(at..at + 2, "19")).unwrap();
    let next = doc.reparse(&edit).unwrap();
    assert!(!next.is_recovered());
    assert!(next.reuse_stats().nodes_reused > 0);
    assert!((64..=at).contains(&next.reuse_stats().resumed_at));
}
#[test]
fn byte_view_shares_the_pinned_declarations_without_blocks() {
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/go_byte_declarations.jsonl")).unwrap();
    let line = pin["line"].as_str().unwrap().replace('\n', "\r\n");
    let source = format!("package p\r\n{}", line.repeat(n(&pin["count"])));
    let state = EditorState::with_extensions(&source, go_language().viewport_extension()).unwrap();
    let mut view = EditorView::<()>::new(state);
    let publish = |v: &mut EditorView<()>| {
        let len = v.state().text().len();
        v.force_lr_parsing(NativeLanguage::Go, len, usize::MAX)
            .unwrap();
        v.lr_syntax_tree(NativeLanguage::Go, len).unwrap()
    };
    let old = publish(&mut view);
    let edit = ChangeSet::single(Change::new(8..9, pin["insert"].as_str().unwrap())).unwrap();
    view.update(Transaction::new(edit), (), |_| (None, ()))
        .unwrap();
    let next = publish(&mut view);
    fn decls(t: &SyntaxTree) -> Vec<codemirror_syntax::SyntaxNode<'_>> {
        t.raw()
            .root()
            .children()
            .filter(|node| node.name() == "VarDecl")
            .collect()
    }
    let before = decls(&old.tree);
    let after = decls(&next.tree);
    assert_eq!(before.len(), n(&pin["count"]));
    assert_eq!(before.len(), after.len());
    let shared: Vec<_> = before
        .iter()
        .zip(after)
        .enumerate()
        .filter_map(|(i, (a, b))| a.shares_record(b).then_some(i))
        .collect();
    assert_eq!(json!(shared), pin["shared"]);
}

#[test]
fn byte_view_keeps_real_records_in_original_coordinates() {
    const GO: NativeLanguage = NativeLanguage::Go;
    for r in rows() {
        let doc = input(&r);
        let state = EditorState::with_extensions(&doc, go_language().viewport_extension()).unwrap();
        let mut view = EditorView::<()>::new(state);
        let publish = |v: &mut EditorView<()>| {
            let len = v.state().text().len();
            v.force_lr_parsing(GO, len, usize::MAX).unwrap();
            v.lr_syntax_tree(GO, len).unwrap()
        };
        let old = publish(&mut view);
        let edits = changes(&doc, r["changes"].as_array().unwrap());
        view.update(Transaction::new(edits), (), |_| (None, ()))
            .unwrap();
        let new = publish(&mut view);
        assert_eq!(
            tree_summary(&new.tree, view.state().text().as_str()),
            r["tree"],
            "{}",
            r["name"]
        );
        assert_eq!(
            json!(
                blocks(&old.tree)
                    .iter()
                    .zip(blocks(&new.tree))
                    .map(|(a, b)| a.shares_record(b))
                    .collect::<Vec<_>>()
            ),
            r["shared"],
            "{}",
            r["name"]
        );
        assert_eq!(tree_summary(&old.tree, &doc), r["before"]);
        let before_second = view.state().text().clone();
        let second = changes(before_second.as_str(), std::slice::from_ref(&r["follow"]));
        view.update(Transaction::new(second), (), |_| (None, ()))
            .unwrap();
        let end = publish(&mut view);
        let s = tree_summary(&end.tree, view.state().text().as_str());
        let shared = json!(
            blocks(&new.tree)
                .iter()
                .zip(blocks(&end.tree))
                .map(|(a, b)| a.shares_record(b))
                .collect::<Vec<_>>()
        );
        assert_eq!(s, r["final"], "{}", r["name"]);
        assert_eq!(shared, r["finalShared"], "{}", r["name"]);
        assert_eq!(tree_summary(&new.tree, before_second.as_str()), r["tree"]);
        assert_eq!(tree_summary(&old.tree, &doc), r["before"]);
    }
}
