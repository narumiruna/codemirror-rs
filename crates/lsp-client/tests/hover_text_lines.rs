use codemirror_lsp_client::{
    DocumentWorkspace, LspClient, LspError, Position, PositionIndex,
    features::{Documentation, FeatureError, hover_request},
};
use codemirror_state::{EditorState, Text};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

#[test]
fn attached_hover_uses_the_pinned_logical_line_coordinates() {
    let mut rows = include_str!("fixtures/lsp_hover_text_lines.jsonl")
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

    for name in ["content-cr", "content-cr-before-lf", "content-crlf"] {
        let row = rows.next().unwrap();
        assert_eq!(row["name"], name);
        let lines: Vec<_> = row["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        let state = EditorState::from_text(Text::from_lines(&lines));
        let mut view = EditorView::<()>::new(state);
        let mut client = LspClient::default();
        client.attach(&mut view, uri, "plaintext").unwrap();
        client.connected(&header["capabilities"]).unwrap();
        assert_eq!(client.flush().unwrap(), [row["didOpen"].clone()], "{name}");

        let offset = usize::try_from(row["byteOffset"].as_u64().unwrap()).unwrap();
        client.with_workspace(|workspace| {
            let request = hover_request(workspace, uri, offset).unwrap();
            assert_eq!(request.method(), row["method"], "{name}");
            assert_eq!(request.params(), &row["params"], "{name}");
            let hover = request.resolve(workspace, &row["result"]).unwrap().unwrap();
            assert_eq!(
                hover.contents,
                [Documentation::PlainText(name.into())],
                "{name}"
            );
            let tooltip = hover.tooltip();
            assert_eq!(
                json!({"from": tooltip.pos, "to": tooltip.end, "above": tooltip.above}),
                row["hover"],
                "{name}"
            );
        });
    }
    assert!(rows.next().is_none());
}

#[test]
fn raw_hover_keeps_protocol_line_endings() {
    let uri = "file:///memory/hover.txt";
    let assert_raw_hover = |workspace: &DocumentWorkspace| {
        let index = PositionIndex::new(workspace.file(uri).unwrap().synced());
        for (byte, line) in [(7, 1), (9, 2), (11, 3)] {
            let position = Position { line, character: 0 };
            assert_eq!(index.position(byte), Ok(position));
            assert_eq!(index.offset(position), Ok(byte));
            let request = hover_request(workspace, uri, byte).unwrap();
            assert_eq!(
                request.params()["position"],
                json!({"line": line, "character": 0})
            );
        }
        assert!(matches!(
            hover_request(workspace, uri, 6),
            Err(FeatureError::Protocol(LspError::InvalidByteOffset(6)))
        ));
    };

    let text = Text::from_lines(&["a😀\r", "b\rc", "d"]);
    let mut workspace = DocumentWorkspace::default();
    workspace.open_file(uri, "plaintext", text.clone()).unwrap();
    assert_raw_hover(&workspace);

    let mut client = LspClient::default();
    let mut view = EditorView::<()>::new(EditorState::new(text.as_str()));
    client.attach(&mut view, uri, "plaintext").unwrap();
    client.with_workspace(assert_raw_hover);
}
