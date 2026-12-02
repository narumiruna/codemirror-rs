use codemirror_lsp_client::{
    DocumentWorkspace, LspClient, LspError,
    features::FeatureError,
    signature::{SignatureEffect, SignatureTrigger, signature_request},
};
use codemirror_state::{EditorSelection, EditorState, Text};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

const URI: &str = "file:///memory/signature.txt";

#[test]
fn attached_signature_requests_use_stored_line_positions() {
    let caps =
        json!({"signatureHelpProvider": {}, "textDocumentSync": {"openClose": true, "change": 2}});
    for row in include_str!("fixtures/lsp_signature_text_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let caret: usize = serde_json::from_value(row["caret"].clone()).unwrap();
        let state = if let Some(lines) = row["lines"].as_array() {
            let lines: Vec<_> = lines.iter().map(|line| line.as_str().unwrap()).collect();
            EditorState::from_text(Text::from_lines(&lines))
        } else {
            EditorState::new(
                row["open"]["params"]["textDocument"]["text"]
                    .as_str()
                    .unwrap(),
            )
        };
        let mut client = LspClient::default();
        let mut view = EditorView::<()>::new(state);
        view.set_selection(EditorSelection::single(caret, caret))
            .unwrap();
        client.attach(&mut view, URI, "plaintext").unwrap();
        client.connected(&caps).unwrap();
        assert_eq!(
            json!(client.flush().unwrap()),
            json!([row["open"]]),
            "{name}"
        );
        client.with_workspace(|ws| {
            let request = signature_request(ws, URI, caret, SignatureTrigger::Invoked, None)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(request.method(), row["method"], "{name}");
            assert_eq!(*request.params(), row["params"], "{name}");
            let SignatureEffect::Show(tooltip) = request.resolve(ws, &row["result"], None).unwrap()
            else {
                panic!("{name}: expected a tooltip")
            };
            assert_eq!(json!(tooltip.anchor(ws).unwrap()), row["anchor"], "{name}");
        });
    }
}

#[test]
fn unattached_signature_requests_keep_protocol_lines() {
    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file(URI, "plaintext", Text::from_lines(&["s\r", "a\r\nf("]))
        .unwrap();
    assert_eq!(
        signature_request(&workspace, URI, 2, SignatureTrigger::Invoked, None).unwrap_err(),
        FeatureError::Protocol(LspError::InvalidByteOffset(2))
    );
    let request = signature_request(&workspace, URI, 8, SignatureTrigger::Invoked, None).unwrap();
    assert_eq!(
        request.params()["position"],
        json!({"line": 2, "character": 2})
    );
}
