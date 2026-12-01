use codemirror_rs::{
    Text,
    lsp::{
        DocumentWorkspace,
        features::{CompletionEditMode, CompletionTrigger, completion_request},
    },
};
use serde_json::{Value, json};

#[test]
fn plain_insertion_text_matches_the_pinned_picker() {
    let replay = include_str!("fixtures/lsp_completion_insert_text.jsonl");
    assert_eq!(replay.lines().count(), 6);
    let mut rows = replay
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "@codemirror/lsp-client")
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
    let text = Text::new(header["doc"].as_str().unwrap());
    let caret = usize::try_from(header["caret"].as_u64().unwrap()).unwrap();
    let mut workspace = DocumentWorkspace::default();
    workspace.open_file(uri, "plaintext", text.clone()).unwrap();
    let request = completion_request(&workspace, uri, caret, CompletionTrigger::Invoked).unwrap();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        assert_eq!(request.method(), row["method"], "{name}");
        assert_eq!(request.params(), &row["params"], "{name}");
        let list = request
            .resolve(&workspace, &row["result"])
            .unwrap()
            .unwrap();
        let plan = list
            .plan(&workspace, 0, CompletionEditMode::Insert)
            .unwrap();
        let mut accepted = text.clone();
        plan.changes.apply_to(&mut accepted).unwrap();
        assert_eq!(
            accepted.as_str(),
            row["accepted"].as_str().unwrap(),
            "{name}"
        );
    }
}

#[test]
fn an_explicit_empty_edit_still_deletes_the_range() {
    let uri = "file:///fixture.txt";
    let mut doc = Text::new("😀 pr");
    let mut workspace = DocumentWorkspace::default();
    workspace.open_file(uri, "plaintext", doc.clone()).unwrap();
    let request =
        completion_request(&workspace, uri, doc.len(), CompletionTrigger::Invoked).unwrap();
    let result = json!([{"label": "print", "textEdit": {"newText": "", "range": {
        "start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 5}
    }}}]);
    let list = request.resolve(&workspace, &result).unwrap().unwrap();
    let plan = list
        .plan(&workspace, 0, CompletionEditMode::Insert)
        .unwrap();
    plan.changes.apply_to(&mut doc).unwrap();
    assert_eq!(doc.as_str(), "😀 ");
}
