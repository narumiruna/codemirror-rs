use codemirror_rs::{
    Change, ChangeSet, Text,
    lsp::{
        DocumentWorkspace,
        features::{CompletionEditMode, CompletionTrigger, FeatureError, completion_request},
    },
};
use serde_json::{Value, json};

#[test]
fn completion_reports_the_pinned_stock_reuse_rule() {
    let mut rows = include_str!("fixtures/lsp_completion_validity.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap());
    let header = rows.next().unwrap();
    let pins: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = pins["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(header["integrity"], pin["integrity"]);
    assert_eq!(
        header["package"],
        format!(
            "@codemirror/lsp-client@{}",
            pin["version"].as_str().unwrap()
        )
    );
    let uri = header["uri"].as_str().unwrap();
    let doc = header["doc"].as_str().unwrap();
    let caret = usize::try_from(header["caret"].as_u64().unwrap()).unwrap();
    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file(uri, "plaintext", Text::new(doc))
        .unwrap();
    let request = completion_request(&workspace, uri, caret, CompletionTrigger::Invoked).unwrap();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        assert_eq!(request.params(), &row["params"], "{name}");
        let list = request
            .resolve(&workspace, &row["result"])
            .unwrap()
            .unwrap();
        for pair in row["validity"].as_array().unwrap() {
            let text = pair[0].as_str().unwrap();
            assert_eq!(list.valid_for(text), pair[1].as_bool(), "{name}: {text:?}");
        }
    }
}

#[test]
fn matching_filter_text_does_not_authorize_a_touched_edit_range() {
    let uri = "file:///fixture.txt";
    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file(uri, "plaintext", Text::new("foo"))
        .unwrap();
    let request = completion_request(&workspace, uri, 3, CompletionTrigger::Invoked).unwrap();
    let list = request
        .resolve(&workspace, &json!([{"label": ".foobar"}]))
        .unwrap()
        .unwrap();
    assert!(
        list.plan(&workspace, 0, CompletionEditMode::Replace)
            .is_ok()
    );
    let edit = ChangeSet::single(Change::new(0..3, ".fo")).unwrap();
    workspace.record_change(uri, &edit).unwrap();
    assert_eq!(list.valid_for(".fo"), Some(true));
    assert!(matches!(
        list.plan(&workspace, 0, CompletionEditMode::Replace),
        Err(FeatureError::StaleResponse { .. })
    ));
}
