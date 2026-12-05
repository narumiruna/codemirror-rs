use codemirror_language::lezer::SyntaxTree;
use codemirror_languages::{
    language::json::json_syntax_utf16,
    language_data::{JsonLanguage, json_language},
};
use codemirror_state::utf16::{Change, ChangeSet, EditorSelection, EditorState, Text, TextInput};
use codemirror_syntax::SyntaxNode;
use serde_json::Value;

fn seed_text() -> Text {
    let pad = " ".repeat(64);
    let lines = [
        "[\"🧪x\",20,21,".into(),
        format!("{pad}{{\"marker\":\"😀{}\",", "a".repeat(4200)),
        "\"values\":[0,1]}".into(),
        format!("{pad},22,23,"),
        "1]".into(),
    ];
    let units: Vec<Vec<u16>> = lines
        .iter()
        .map(|line| line.encode_utf16().collect())
        .collect();
    Text::from_lines(&units.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn rows(tree: &SyntaxTree) -> Vec<[usize; 4]> {
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push([depth, usize::from(node.term()), range.start, range.end]);
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    rows
}

fn object(tree: &SyntaxTree) -> SyntaxNode<'_> {
    tree.raw()
        .root()
        .children()
        .next()
        .unwrap()
        .children()
        .find(|node| node.name() == "Object")
        .unwrap()
}

fn attach(text: &Text, language: &JsonLanguage) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(0, 0),
        language.utf16_extension(),
    )
    .unwrap()
}

fn assert_shared(old: SyntaxNode<'_>, new: SyntaxNode<'_>, shift: usize) {
    let mut pending = vec![(old, new)];
    while let Some((old, new)) = pending.pop() {
        assert!(
            old.shares_record(new),
            "the shifted subtree must share its immutable records"
        );
        let range = old.range();
        assert_eq!(new.range(), range.start + shift..range.end + shift);
        assert_eq!(old.children().len(), new.children().len());
        pending.extend(old.children().zip(new.children()));
    }
}

#[test]
fn synchronous_edit_shares_the_pinned_shifted_object() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/json_unit_structural_reuse.jsonl")).unwrap();
    let edits: Vec<(usize, usize, Vec<u16>)> =
        serde_json::from_value(fixture["edits"].clone()).unwrap();
    let expected_before: Vec<[usize; 4]> =
        serde_json::from_value(fixture["before"].clone()).unwrap();
    let expected_after: Vec<[usize; 4]> = serde_json::from_value(fixture["after"].clone()).unwrap();
    let text = seed_text();
    let language = json_language().configure(Some(true), None);
    let state = attach(&text, &language);
    let changes = ChangeSet::of(
        text.len(),
        edits.iter().map(|(from, to, insert)| {
            Change::new(*from..*to, Text::from_lines(&[insert]).unwrap())
        }),
    )
    .unwrap();
    let seed = json_syntax_utf16(&state).unwrap().unwrap();
    let next = state.update(&changes, None).unwrap();
    let hot = json_syntax_utf16(&next.state).unwrap().unwrap();
    let cold = language.parse_utf16(next.state.text()).unwrap();
    assert_eq!(next.state.text().line_count(), 5);
    assert_eq!(
        next.state
            .text()
            .iter_units(4..6)
            .unwrap()
            .collect::<Vec<_>>(),
        [0xd83d, 0xddea]
    );
    assert_eq!(rows(seed.tree()), expected_before);
    assert_eq!(rows(hot.tree()), expected_after);
    assert_eq!(rows(&cold), expected_after);
    assert!(!object(seed.tree()).shares_record(object(&cold)));
    assert_shared(object(seed.tree()), object(hot.tree()), 2);
    assert_eq!(hot.tree().raw().reused_subtrees(), 1);
    assert_eq!(hot.tree().reuse_stats(), Default::default());
    assert_eq!(hot.tree().reused_suffix_actions(), 0);

    let restored = next.state.update(&next.inverse, None).unwrap().state;
    let restored = json_syntax_utf16(&restored).unwrap().unwrap();
    assert_eq!(restored.text(), &text);
    assert_eq!(rows(restored.tree()), expected_before);
    assert_shared(object(seed.tree()), object(restored.tree()), 0);
    assert_eq!(restored.tree().raw().reused_subtrees(), 1);
}

#[test]
fn unit_recovery_neither_publishes_nor_seeds_structural_reuse() {
    let text = seed_text();
    let language = json_language();
    let state = attach(&text, language);
    let seed = json_syntax_utf16(&state).unwrap().unwrap();
    let changes = ChangeSet::of(
        text.len(),
        [
            Change::new(2..3, Text::from_lines(&[&[97, 98, 0xd83d]]).unwrap()),
            Change::new(
                text.len() - 2..text.len() - 1,
                Text::from_lines(&[&[0x22, 0xd800, 0x22]]).unwrap(),
            ),
        ],
    )
    .unwrap();
    let next = state.update(&changes, None).unwrap();
    let recovered = json_syntax_utf16(&next.state).unwrap().unwrap();
    let cold = language.parse_utf16(next.state.text()).unwrap();
    let recovered_rows = rows(recovered.tree());
    assert!(recovered_rows.iter().any(|row| row[1] == 0));
    assert_eq!(recovered_rows, rows(&cold));
    assert_eq!(recovered.tree().raw().reused_subtrees(), 0);
    assert!(!object(seed.tree()).shares_record(object(recovered.tree())));

    let strict = attach(&text, &language.configure(Some(true), None));
    assert!(strict.update(&changes, None).is_err());
    let repaired = next.state.update(&next.inverse, None).unwrap().state;
    let repaired = json_syntax_utf16(&repaired).unwrap().unwrap();
    assert_eq!(rows(repaired.tree()), rows(seed.tree()));
    assert_eq!(repaired.tree().raw().reused_subtrees(), 0);
    assert!(!object(recovered.tree()).shares_record(object(repaired.tree())));
}
