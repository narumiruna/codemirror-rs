use std::sync::Arc;

use codemirror_language::lezer::SyntaxTree;
use codemirror_languages::{
    language::lezer_grammar::{LezerUnitViewport, lezer_syntax_utf16, parse_raw_utf16},
    language_data::lezer_language,
};
use codemirror_state::utf16::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Text, TextInput, TransactionPlan,
};
use codemirror_syntax::SyntaxNode;
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lezer_unit_declaration_identity.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn document(row: &Value) -> Text {
    let runs: Vec<Vec<(u16, usize)>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let lines: Vec<Vec<_>> = runs
        .into_iter()
        .map(|line| {
            line.into_iter()
                .flat_map(|(unit, n)| std::iter::repeat_n(unit, n))
                .collect()
        })
        .collect();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn plan(state: &EditorState, row: &Value) -> TransactionPlan {
    let edits: Vec<(usize, usize, String)> = serde_json::from_value(row["edits"].clone()).unwrap();
    let changes = edits.into_iter().map(|(from, to, insert)| {
        Change::new(
            from..to,
            Text::from_units(&insert.encode_utf16().collect::<Vec<_>>()).unwrap(),
        )
    });
    TransactionPlan::new(ChangeSet::of(state.text().len(), changes).unwrap())
}

fn rows(tree: &SyntaxTree) -> Value {
    let mut rows = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let r = node.range();
        rows.push(json!([depth, node.term(), node.name(), r.start, r.end]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn target(tree: &SyntaxTree, at: usize) -> SyntaxNode<'_> {
    let node = tree
        .raw()
        .root()
        .children()
        .find(|n| n.term() == 4 && n.range().start == at)
        .unwrap();
    assert!(node.range().len() > 1024);
    node
}

fn assert_records(old: SyntaxNode<'_>, new: SyntaxNode<'_>, shared: bool) {
    let mut pending = vec![(old, new)];
    while let Some((old, new)) = pending.pop() {
        assert_eq!(
            old.shares_record(new),
            shared,
            "{} {:?}",
            new.name(),
            new.range()
        );
        assert_eq!(old.children().len(), new.children().len());
        pending.extend(old.children().zip(new.children()));
    }
}

#[test]
fn pinned_shifted_declaration_shares_records_but_same_shape_edit_does_not() {
    for row in fixtures() {
        let strict = row["strict"].as_bool().unwrap();
        let language = lezer_language().configure(Some(strict), None);
        let doc = document(&row);
        let start = serde_json::from_value(row["start"].clone()).unwrap();
        let at = serde_json::from_value(row["at"].clone()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            language.utf16_extension(),
        )
        .unwrap();
        let old = lezer_syntax_utf16(&state).unwrap().unwrap();
        assert!(old.complete());
        assert_eq!(rows(old.tree()), row["before"]);
        let old_target = target(old.tree(), start);
        let tx = plan(&state, &row).apply(&state).unwrap();
        let next = tx.state;
        let new = lezer_syntax_utf16(&next).unwrap().unwrap();
        assert!(new.complete());
        assert_eq!(rows(new.tree()), row["after"]);
        let raw = parse_raw_utf16(&next.text().to_units(), strict).unwrap();
        assert_eq!(rows(&raw), row["after"]);
        assert_records(old_target, target(&raw, at), false);
        let new_target = target(new.tree(), at);
        assert_records(old_target, new_target, row["shared"].as_bool().unwrap());
        assert_eq!(new.tree().raw().reused_subtrees(), 0, "no LR subtree skip");
        assert!(
            !old.tree()
                .raw()
                .root()
                .shares_record(new.tree().raw().root())
        );
        assert_eq!(old.text(), &doc);
        assert_eq!(rows(old.tree()), row["before"]);
        assert!(Arc::ptr_eq(
            &old,
            &lezer_syntax_utf16(&state).unwrap().unwrap()
        ));

        // No scheduling changes: completed explicit viewport output stays exact.
        let mut worker = LezerUnitViewport::default();
        let viewport = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            language.viewport_extension_utf16(),
        )
        .unwrap();
        let viewport = worker
            .force(&viewport, doc.len(), 1000)
            .unwrap()
            .unwrap()
            .state;
        assert_eq!(
            rows(lezer_syntax_utf16(&viewport).unwrap().unwrap().tree()),
            row["before"]
        );
        let viewport = plan(&viewport, &row).apply(&viewport).unwrap().state;
        let viewport = worker
            .force(&viewport, next.text().len(), 1000)
            .unwrap()
            .unwrap()
            .state;
        assert_eq!(
            rows(lezer_syntax_utf16(&viewport).unwrap().unwrap().tree()),
            row["after"]
        );
    }
}

#[test]
fn repeated_edits_keep_identity_only_with_the_same_attachment() {
    let row = fixtures().find(|row| row["id"] == "shifted").unwrap();
    let language = lezer_language();
    let doc = document(&row);
    let start = serde_json::from_value(row["start"].clone()).unwrap();
    let at = serde_json::from_value(row["at"].clone()).unwrap();
    let slot = Compartment::new();
    let first = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        slot.of(language.utf16_extension()),
    )
    .unwrap();
    let original = lezer_syntax_utf16(&first).unwrap().unwrap();
    let second = plan(&first, &row).apply(&first).unwrap().state;
    let current = lezer_syntax_utf16(&second).unwrap().unwrap();
    let old = target(original.tree(), start);
    assert_records(old, target(current.tree(), at), true);

    // Undo using old-coordinate inverse edits. Sharing composes a negative shift.
    let undo = plan(&first, &row).changes.invert(first.text()).unwrap();
    let third = TransactionPlan::new(undo.clone())
        .apply(&second)
        .unwrap()
        .state;
    let syntax = lezer_syntax_utf16(&third).unwrap().unwrap();
    assert_eq!(third.text(), first.text());
    assert_eq!(rows(syntax.tree()), row["before"]);
    assert_records(old, target(syntax.tree(), start), true);

    let mut reconfigure = TransactionPlan::new(undo);
    reconfigure.effects =
        vec![slot.reconfigure(language.configure(Some(true), None).utf16_extension())];
    let changed = reconfigure.apply(&second).unwrap().state;
    let syntax = lezer_syntax_utf16(&changed).unwrap().unwrap();
    assert_eq!(rows(syntax.tree()), row["before"]);
    assert_records(old, target(syntax.tree(), start), false);
}

#[test]
fn unshifted_unguarded_and_recovered_trees_keep_fresh_records() {
    let row = fixtures().find(|row| row["id"] == "shifted").unwrap();
    let doc = document(&row);
    let start = doc.line(5).unwrap().range.start;
    let left = doc.line(3).unwrap().range.start;
    let tail = doc.line(9).unwrap().range.start;
    let change = |from, to, text: &str| {
        Change::new(
            from..to,
            Text::from_units(&text.encode_utf16().collect::<Vec<_>>()).unwrap(),
        )
    };
    for (id, edits, offset, has_error) in [
        (
            "unshifted",
            [change(13, 16, "new"), change(tail + 8, tail + 11, "fin")],
            0,
            false,
        ),
        (
            "no left guard",
            [
                change(left + 8, left + 9, "abcd"),
                change(tail + 8, tail + 11, "fin"),
            ],
            3,
            false,
        ),
        (
            "recovered tail",
            [change(13, 16, "longer"), change(tail + 12, tail + 12, " =")],
            3,
            true,
        ),
    ] {
        let language = lezer_language();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            language.utf16_extension(),
        )
        .unwrap();
        let old = lezer_syntax_utf16(&state).unwrap().unwrap();
        let changes = ChangeSet::of(doc.len(), edits).unwrap();
        let next = TransactionPlan::new(changes.clone())
            .apply(&state)
            .unwrap()
            .state;
        let new = lezer_syntax_utf16(&next).unwrap().unwrap();
        let cold = parse_raw_utf16(&next.text().to_units(), false).unwrap();
        assert_eq!(rows(new.tree()), rows(&cold), "{id}");
        assert_eq!(
            rows(&cold)
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row[1] == 0),
            has_error,
            "{id}"
        );
        assert_records(
            target(old.tree(), start),
            target(new.tree(), start + offset),
            false,
        );
        if has_error {
            let strict = EditorState::new_with_extensions(
                TextInput::Text(&doc),
                EditorSelection::single(0, 0),
                language.configure(Some(true), None).utf16_extension(),
            )
            .unwrap();
            let snapshot = lezer_syntax_utf16(&strict).unwrap().unwrap();
            assert!(TransactionPlan::new(changes).apply(&strict).is_err());
            assert!(Arc::ptr_eq(
                &snapshot,
                &lezer_syntax_utf16(&strict).unwrap().unwrap()
            ));
        }
    }
}
