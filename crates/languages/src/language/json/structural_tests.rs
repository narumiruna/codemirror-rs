use std::{fmt::Write, ops::Range};

use codemirror_syntax::{SyntaxNode, SyntaxTree, TreeFragment};
use serde_json::{Value, json};

use super::{ChangeSet, JsonDocument, Text, lr};
use crate::{
    Change, EditorState, Transaction,
    language_data::{NativeSyntax, attached_language_snapshot, json_language},
};

mod small_fragments;

fn middle() -> String {
    let pad = " ".repeat(64);
    let payload = (0..2200)
        .map(|i| (i % 13).to_string())
        .collect::<Vec<_>>()
        .join(",");
    format!(",20,21,{pad}{{\"marker\":\"😀\",\"values\":[{payload}]}}{pad},22,23,")
}

fn edit(
    doc: &JsonDocument,
    left: Range<usize>,
    new_left: &str,
    right: Range<usize>,
    new_right: &str,
) -> JsonDocument {
    let changes = ChangeSet::new(vec![
        Change::new(left, new_left),
        Change::new(right, new_right),
    ])
    .unwrap();
    doc.reparse(&changes).unwrap()
}

fn original_tree(doc: &JsonDocument) -> &SyntaxTree {
    doc.incremental.as_ref().unwrap().raw()
}

fn object(tree: &SyntaxTree) -> SyntaxNode<'_> {
    tree.root()
        .children()
        .next()
        .unwrap()
        .children()
        .find(|n| n.name() == "Object")
        .unwrap()
}

fn rows(tree: &SyntaxTree) -> (usize, String) {
    rows_with(tree, |pos| pos)
}

fn rows_with(tree: &SyntaxTree, source_at: impl Fn(usize) -> usize) -> (usize, String) {
    let mut pending = vec![(0, tree.root())];
    let mut rows = String::new();
    let mut count = 0;
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        writeln!(
            rows,
            "{depth} {} {} {}",
            node.term(),
            source_at(range.start),
            source_at(range.end)
        )
        .unwrap();
        count += 1;
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    (count, rows)
}

fn digest(count: usize, visible: &str, span: Range<usize>) -> Value {
    let hash = visible.bytes().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    json!({"rows": count, "hash": format!("{hash:x}"), "object": [span.start, span.end]})
}

fn pinned(case: usize) -> Value {
    serde_json::from_str(
        include_str!("../../../tests/fixtures/json_structural_reuse.jsonl")
            .lines()
            .nth(case)
            .unwrap(),
    )
    .unwrap()
}

fn assert_shared(old: SyntaxNode<'_>, new: SyntaxNode<'_>, bytes: isize) {
    let mut pending = vec![(old, new)];
    while let Some((old, new)) = pending.pop() {
        assert!(old.shares_record(new));
        assert_eq!(old.term(), new.term());
        let range = old.range();
        assert_eq!(
            new.range(),
            range.start.wrapping_add_signed(bytes)..range.end.wrapping_add_signed(bytes)
        );
        assert_eq!(old.children().len(), new.children().len());
        pending.extend(old.children().zip(new.children()));
    }
}

#[test]
fn edits_on_both_sides_skip_and_share_the_pinned_object() {
    let before = format!("[0{}1]", middle());
    let seed = JsonDocument::parse(Text::new(&before));
    let hot = edit(
        &seed,
        1..2,
        "\"🧪x\"",
        before.len() - 2..before.len() - 1,
        "false",
    );
    assert_eq!(hot.reused_subtrees(), 1);
    assert_eq!(hot.reuse_stats(), Default::default());
    assert_eq!(hot.reused_suffix_actions(), 0);
    let cold = JsonDocument::parse(hot.text().clone());
    let old = object(original_tree(&seed));
    let shared = object(original_tree(&hot));
    assert_shared(old, shared, 6);
    assert!(!shared.shares_record(object(original_tree(&cold))));

    let (count, visible) = rows(original_tree(&hot));
    let (cold_count, cold_rows) = rows(original_tree(&cold));
    assert_eq!((count, &visible), (cold_count, &cold_rows));
    assert_eq!(digest(count, &visible, shared.range()), pinned(0));

    // Change both the record ID and byte offset of the subtree on the next
    // edit. The published records still belong to the initial parse.
    let len = hot.text().len();
    let again = edit(&hot, 1..8, "[],3", len - 6..len - 1, "0");
    assert_eq!(again.reused_subtrees(), 1);
    assert_shared(old, object(original_tree(&again)), 3);
    let fresh = JsonDocument::parse(again.text().clone());
    assert_eq!(rows(original_tree(&again)), rows(original_tree(&fresh)));
}

#[test]
fn normalized_interior_graft_survives_joined_crlf_at_both_edges() {
    let middle = middle();
    let before = format!("[0\n{middle}\r1]");
    let expected = format!("[\"🧪x\"\r\n{middle}\r\nfalse]");
    let mut state = EditorState::with_extensions(&before, json_language().extension()).unwrap();
    let retained = attached_language_snapshot(&state).unwrap();
    let NativeSyntax::Json(seed) = retained.syntax() else {
        panic!("expected the configured JSON attachment");
    };
    let changes = ChangeSet::new(vec![
        Change::new(1..2, "\"🧪x\"\r"),
        Change::new(before.len() - 2..before.len() - 1, "\nfalse"),
    ])
    .unwrap();
    state.update(Transaction::new(changes)).unwrap();
    let current = attached_language_snapshot(&state).unwrap();
    let NativeSyntax::Json(hot) = current.syntax() else {
        panic!("expected the updated JSON attachment");
    };
    assert_eq!(seed.text().as_str(), before);
    assert_eq!(hot.root().node_type().id(), seed.root().node_type().id());
    assert_eq!(hot.reused_subtrees(), 1);
    assert_eq!(hot.text().as_str(), expected);
    let shared = object(original_tree(hot));
    assert_shared(object(original_tree(seed)), shared, 6);
    let offsets = hot.editor_offsets.as_ref().unwrap();
    let source_at = |at| offsets.original_byte(at);
    let span = shared.range();
    let span = source_at(span.start)..source_at(span.end);
    let (count, visible) = rows_with(original_tree(hot), source_at);
    assert_eq!(digest(count, &visible, span), pinned(1));
    let cold = JsonDocument::parse_editor(hot.text().clone(), true);
    assert_eq!(rows(original_tree(hot)), rows(original_tree(&cold)));
    assert_eq!(
        hot.nodes.iter().map(|node| &node.range).collect::<Vec<_>>(),
        cold.nodes
            .iter()
            .map(|node| &node.range)
            .collect::<Vec<_>>()
    );
    // The two edits in reverse split the normalized CRLF again.
    let end = hot.text().len();
    let restored = edit(hot, 1..9, "0", end - 7..end - 1, "1");
    assert_eq!(restored.text().as_str(), before);
    assert_eq!(restored.reused_subtrees(), 1);
    assert_shared(
        object(original_tree(seed)),
        object(original_tree(&restored)),
        0,
    );
}

#[test]
fn rejects_unverified_bytes_lookahead_and_recovery_proofs() {
    let middle = middle();
    let before = format!("[0{middle}1]");
    let after = format!("[\"🧪x\"{middle}false]");
    let parser = lr::PARSER.raw();
    let old = parser
        .parse_incremental_json_recovering(&before, &[])
        .unwrap();
    let unchanged = TreeFragment {
        tree: &old,
        old_range: 2..before.len() - 2,
        new_range: 8..after.len() - 6,
    };
    let stale = after.replacen("\"marker\"", " \"marke\"", 1);
    assert_eq!(stale.len(), after.len());
    let hot = parser
        .parse_incremental_json_recovering(&stale, std::slice::from_ref(&unchanged))
        .unwrap();
    let cold = parser
        .parse_incremental_json_recovering(&stale, &[])
        .unwrap();
    assert_eq!(hot.reused_subtrees(), 0);
    assert_eq!(rows(&hot), rows(&cold));

    // The closing brace scan read the following byte. A fragment that
    // includes the full Object but not that byte cannot share the Object.
    let end = object(&old).range().end;
    let short = TreeFragment {
        old_range: 2..end,
        new_range: 8..end + 6,
        ..unchanged
    };
    let hot = parser
        .parse_incremental_json_recovering(&after, &[short])
        .unwrap();
    let cold = parser
        .parse_incremental_json_recovering(&after, &[])
        .unwrap();
    assert!(!object(&old).shares_record(object(&hot)));
    // The inner Array's lookahead, unlike the Object's, is still verified.
    fn values(node: SyntaxNode<'_>) -> SyntaxNode<'_> {
        node.children()
            .filter(|n| n.name() == "Property")
            .nth(1)
            .unwrap()
            .children()
            .find(|n| n.name() == "Array")
            .unwrap()
    }
    assert_eq!(hot.reused_subtrees(), 1);
    assert_shared(values(object(&old)), values(object(&hot)), 6);
    assert_eq!(rows(&hot), rows(&cold));

    let broken = edit(
        &JsonDocument::parse(Text::new(&before)),
        1..2,
        "\"🧪x\"",
        before.len() - 2..before.len() - 1,
        ":",
    );
    assert_eq!(broken.reused_subtrees(), 0);
    assert!(broken.diagnostic().is_some());
    let len = broken.text().len();
    let repaired = edit(&broken, 1..8, "0", len - 2..len - 1, "1");
    assert_eq!(repaired.reused_subtrees(), 0);
    assert!(repaired.diagnostic().is_none());
    assert_eq!(repaired.text().as_str(), before);
}

#[test]
fn unit_proofs_require_exact_units_and_the_closing_lookahead() {
    let middle = middle();
    let before: Vec<_> = format!("[0{middle}1]").encode_utf16().collect();
    let after: Vec<_> = format!(r#"["🧪x"{middle}false]"#).encode_utf16().collect();
    let parser = lr::PARSER.raw();
    let seed = parser
        .parse_incremental_json_units(before.clone(), true, &[])
        .unwrap();
    let unchanged = TreeFragment {
        tree: &seed,
        old_range: 2..before.len() - 2,
        new_range: 6..after.len() - 6,
    };
    let hot = parser
        .parse_incremental_json_units(after.clone(), true, std::slice::from_ref(&unchanged))
        .unwrap();
    assert_shared(object(&seed), object(&hot), 4);

    let mut stale = after.clone();
    let low = stale.iter().position(|&u| u == 0xde00).unwrap();
    stale[low] = 0xde01; // A different pair, at exactly the same unit positions.
    let hot = parser
        .parse_incremental_json_units(stale.clone(), true, std::slice::from_ref(&unchanged))
        .unwrap();
    let cold = parser.parse_json_units(&stale, true).unwrap();
    assert_eq!(hot.reused_subtrees(), 0);
    assert_eq!(rows(&hot), rows(&cold));

    // The Object closes at the right edge; its closing token scan reads
    // one more unit. The shorter fragment cannot verify that read.
    let end = object(&seed).range().end;
    let short = TreeFragment {
        old_range: 2..end,
        new_range: 6..end + 4,
        ..unchanged
    };
    let hot = parser
        .parse_incremental_json_units(after.clone(), true, &[short])
        .unwrap();
    let cold = parser.parse_json_units(&after, true).unwrap();
    assert!(!object(&seed).shares_record(object(&hot)));
    // The long inner Array's closing lookahead is still in the fragment.
    assert_eq!(hot.reused_subtrees(), 1);
    assert_eq!(rows(&hot), rows(&cold));
}
