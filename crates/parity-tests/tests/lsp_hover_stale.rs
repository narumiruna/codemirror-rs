//! In-flight hover reply checks against the pinned browser trace.

use codemirror_rs::{
    Change, ChangeSet, EditorState, Text, Transaction,
    lsp::{
        DocumentWorkspace, LspClient,
        features::{Documentation, FeatureError, hover_request},
    },
    view::EditorView,
};
use serde_json::{Value, json};

fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap()
}

fn byte(value: &Value, key: &str) -> usize {
    usize::try_from(value[key].as_u64().unwrap()).unwrap()
}

#[test]
fn pending_hover_matches_pinned_source_edit_invalidation() {
    let mut rows = include_str!("fixtures/lsp_hover_stale.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap());
    let meta = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(meta["integrity"], pin["integrity"]);
    assert_eq!(
        string(&meta, "package"),
        format!("@codemirror/lsp-client@{}", string(pin, "version"))
    );
    let uri = string(&meta, "uri");
    let other_uri = string(&meta, "otherUri");
    let source_doc = string(&meta, "doc");
    let offset = byte(&meta, "offset");
    for row in rows {
        let name = string(&row, "name");
        let mut client = LspClient::default();
        let mut source = EditorView::<()>::new(EditorState::new(source_doc));
        let mut other = EditorView::<()>::new(EditorState::new(string(&meta, "otherDoc")));
        client.attach(&mut source, uri, "rust").unwrap();
        client.attach(&mut other, other_uri, "rust").unwrap();
        client.connected(&meta["capabilities"]).unwrap();
        assert_eq!(client.flush().unwrap().len(), 2);
        let request = client.with_workspace(|ws| hover_request(ws, uri, offset).unwrap());
        assert_eq!(request.method(), "textDocument/hover");
        assert_eq!(request.params(), &row["params"], "{name}");
        let mut synced = Vec::new();
        for step in row["edits"].as_array().unwrap() {
            if step["sync"] == true {
                synced.extend(client.flush().unwrap());
            } else {
                let view = if string(step, "uri") == uri {
                    &mut source
                } else {
                    &mut other
                };
                let range = byte(step, "from")..byte(step, "to");
                let changes =
                    ChangeSet::single(Change::new(range, string(step, "insert"))).unwrap();
                view.update(Transaction::new(changes), (), |_| (None, ()))
                    .unwrap();
            }
        }
        synced.extend(client.flush().unwrap());
        let params: Vec<_> = synced
            .iter()
            .map(|message| {
                assert_eq!(message["method"], "textDocument/didChange");
                &message["params"]
            })
            .collect();
        assert_eq!(json!(params), row["synced"], "{name}");
        client.with_workspace(|ws| {
            let reply = request.resolve(ws, &meta["result"]);
            if let Some(text) = row["hover"].as_str() {
                let hover = reply.unwrap().unwrap();
                assert_eq!(hover.contents, [Documentation::PlainText(text.into())]);
                assert_eq!(hover.range, 9..14);
            } else {
                assert_eq!(
                    reply,
                    Err(FeatureError::StaleResponse {
                        uri: uri.into(),
                        requested: 0,
                        current: Some(ws.file(uri).unwrap().version()),
                    }),
                    "{name}"
                );
            }
            if name == "cancel-out-before-sync" {
                let file = ws.file(uri).unwrap();
                assert_eq!(file.draft().as_str(), source_doc);
                assert_eq!(file.version(), request.version());
                let fresh = hover_request(ws, uri, offset).unwrap();
                assert!(fresh.resolve(ws, &meta["result"]).unwrap().is_some());
            }
        });
    }
}

#[test]
fn hover_reply_requires_its_own_attachment_and_session() {
    let uri = "file:///same.rs";
    let mut client = LspClient::default();
    let mut view = EditorView::<()>::new(EditorState::new("word"));
    let attachment = client.attach(&mut view, uri, "rust").unwrap();
    let caps = json!({"hoverProvider":true, "textDocumentSync":2});
    client.connected(&caps).unwrap();
    client.flush().unwrap();
    let request = client.with_workspace(|ws| hover_request(ws, uri, 0).unwrap());
    let result = json!({"contents":{"kind":"plaintext","value":"literal"}});

    let mut different_workspace = DocumentWorkspace::default();
    different_workspace
        .open_file(uri, "rust", Text::new("word"))
        .unwrap();
    let stale = |current| {
        Err(FeatureError::StaleResponse {
            uri: uri.into(),
            requested: 0,
            current,
        })
    };
    assert_eq!(
        request.resolve(&different_workspace, &result),
        stale(Some(0))
    );

    client.disconnected();
    client.connected(&caps).unwrap();
    client.flush().unwrap();
    client.with_workspace(|ws| {
        assert_eq!(request.resolve(ws, &result), stale(Some(0)));
    });
    let request = client.with_workspace(|ws| hover_request(ws, uri, 0).unwrap());
    assert!(view.remove_plugin(attachment));
    client.attach(&mut view, uri, "rust").unwrap();
    client.flush().unwrap();
    client.with_workspace(|ws| {
        assert_eq!(request.resolve(ws, &result), stale(Some(1)));
    });
}
