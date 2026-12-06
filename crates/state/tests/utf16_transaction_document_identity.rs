use std::ptr;

use codemirror_state::{
    EditError,
    utf16::{
        ChangeSet, EditorSelection, EditorState, Text, TransactionChanges, TransactionPlan,
        TransactionSpec,
    },
};
use serde_json::Value;

#[test]
fn document_identity_depends_on_replacement_sections_not_doc_changed() {
    for line in include_str!("fixtures/utf16_transaction_document_identity.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let text = Text::from_json(row["source"].as_str().unwrap()).unwrap();
        let start = EditorState::new(text, EditorSelection::single(0, 0)).unwrap();
        let changes = ChangeSet::from_json(row["wire"].as_str().unwrap()).unwrap();
        let head = usize::try_from(row["head"].as_u64().unwrap()).unwrap();
        let selection = EditorSelection::single(head, head);
        let reused = row["reused"].as_bool().unwrap();
        let doc_changed = row["docChanged"].as_bool().unwrap();
        let result = Text::from_json(row["result"].as_str().unwrap()).unwrap();

        let prepared = start
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                selection: Some(&selection),
                ..TransactionSpec::default()
            }])
            .unwrap();
        let projected = prepared.new_doc().unwrap();
        assert_eq!(ptr::eq(projected, start.text()), reused, "{name}: new_doc");
        assert_eq!(projected, &result, "{name}: exact text and stored breaks");
        assert_eq!(prepared.plan().doc_changed(), doc_changed, "{name}: flag");
        let resolved = prepared.state().unwrap().clone();
        assert_eq!(
            ptr::eq(projected, resolved.text()),
            row["committedProjection"].as_bool().unwrap(),
            "{name}: cached result document"
        );
        let accepted = prepared.apply().unwrap();
        assert!(accepted.state.same_snapshot(&resolved), "{name}: apply");
        assert_eq!(accepted.state.selection(), &selection, "{name}: selection");
        assert_eq!(accepted.doc_changed(), doc_changed, "{name}: accepted flag");

        let direct = start.update(&changes, Some(selection)).unwrap();
        assert_eq!(
            ptr::eq(direct.state.text(), start.text()),
            reused,
            "{name}: update"
        );
        assert_eq!(direct.state.text(), &result, "{name}: update text");
        assert_eq!(direct.doc_changed(), doc_changed, "{name}: update flag");
    }
}

#[test]
fn unchanged_sections_still_check_the_source_length() {
    let state = EditorState::new(
        Text::from_json(r#"["😀", "\udc00"]"#).unwrap(),
        EditorSelection::single(1, 1),
    )
    .unwrap();
    for wire in ["[3]", "[1,2]"] {
        let changes = ChangeSet::from_json(wire).unwrap();
        assert_eq!(
            state.update(&changes, None),
            Err(EditError::MismatchedLength)
        );
        let plan = TransactionPlan::new(changes);
        assert_eq!(
            plan.prepare(&state).new_doc(),
            Err(EditError::MismatchedLength)
        );
    }
}
