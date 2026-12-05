use codemirror_state::{
    Transaction as ByteTransaction,
    utf16::{ChangeSet, EditorSelection, EditorState, Text, TransactionChanges, TransactionSpec},
};
use serde_json::{Value, json};

#[test]
fn lossless_transaction_flags_follow_pinned_wire_geometry_and_events() {
    let state = EditorState::new(
        Text::from_json(r#"["\ud800zxy"]"#).unwrap(),
        EditorSelection::single(0, 0),
    )
    .unwrap();
    for line in include_str!("fixtures/utf16_transaction_flags.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = &row["name"];
        let changes = ChangeSet::from_json(row["wire"].as_str().unwrap()).unwrap();
        let annotations = row["annotations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| {
                ByteTransaction::user_event_annotation().of(event.as_str().unwrap().to_owned())
            })
            .collect::<Vec<_>>();
        let plan = state
            .resolve_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                annotations: &annotations,
                user_event: row["userEvent"].as_str(),
                ..TransactionSpec::default()
            }])
            .unwrap();
        let result = plan.clone().apply(&state).unwrap();
        assert_eq!(json!(plan.doc_changed()), row["docChanged"], "{name}: plan");
        assert_eq!(
            json!(result.doc_changed()),
            row["docChanged"],
            "{name}: result"
        );
        assert_eq!(
            json!(result.state.text() == state.text()),
            row["equal"],
            "{name}: text equality"
        );
        for (probe, expected) in row["probes"]
            .as_array()
            .unwrap()
            .iter()
            .zip(row["hits"].as_array().unwrap())
        {
            let probe = probe.as_str().unwrap();
            assert_eq!(
                json!(plan.is_user_event(probe)),
                *expected,
                "{name}: plan for {probe:?}"
            );
            assert_eq!(
                json!(result.is_user_event(probe)),
                *expected,
                "{name}: result for {probe:?}"
            );
        }
    }
}
