use codemirror_rs::{
    Text,
    lsp::{
        DocumentWorkspace,
        features::{CompletionTrigger, completion_request},
    },
};
use serde_json::Value;

#[test]
fn completion_requests_match_pinned_single_unit_trigger_detection() {
    let mut records = include_str!("fixtures/lsp_completion_trigger.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let meta = records.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(
        meta["package"],
        format!(
            "@codemirror/lsp-client@{}",
            pin["version"].as_str().unwrap()
        )
    );
    assert_eq!(meta["integrity"], pin["integrity"]);
    let uri = meta["uri"].as_str().unwrap();
    for case in records {
        let name = case["name"].as_str().unwrap();
        let doc = case["doc"].as_str().unwrap();
        let caret = usize::try_from(case["caret"].as_u64().unwrap()).unwrap();
        let trigger = if case["explicit"].as_bool().unwrap() {
            Some(CompletionTrigger::Invoked)
        } else {
            doc[..caret]
                .chars()
                .next_back()
                .and_then(|ch| CompletionTrigger::automatic(ch, &meta["capabilities"]))
        };
        let mut workspace = DocumentWorkspace::default();
        workspace
            .open_file(uri, "plaintext", Text::new(doc))
            .unwrap();
        let params = trigger.map_or(Value::Null, |trigger| {
            let request = completion_request(&workspace, uri, caret, trigger).unwrap();
            assert_eq!(request.method(), "textDocument/completion", "{name}");
            request.params().clone()
        });
        assert_eq!(params, case["params"], "{name}");
    }
}
