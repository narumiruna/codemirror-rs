use std::num::NonZeroUsize;

use codemirror_lsp_client::{
    LspClient, LspError,
    rpc::{LspEvent, LspSession, LspState, RpcError, RpcMessage},
};
use codemirror_state::{Change, ChangeSet, EditorState, Transaction};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

const URI: &str = "file:///memory/reconnect.txt";
const PACKAGE: &str = "@codemirror/lsp-client";
const VERSION: &str = "6.3.1";
const INTEGRITY: &str = "sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==";

fn document(units: usize) -> String {
    format!("😀{}", "x".repeat(units - 2))
}

fn edit(view: &mut EditorView<()>, after_emoji: usize, insert: &str) {
    let at = '😀'.len_utf8() + after_emoji;
    let change = ChangeSet::single(Change::new(at..at + 1, insert)).unwrap();
    view.update(Transaction::new(change), (), |_| (None, ()))
        .unwrap();
}

fn check_wire(actual: &[Value], expected: &Value, phase: &str) {
    let expected = expected.as_array().unwrap();
    assert_eq!(actual.len(), expected.len(), "{phase}: message count");
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(actual, expected, "{phase}: {}", expected["method"]);
    }
}

fn fixture(name: &str) -> Value {
    let mut rows = include_str!("fixtures/lsp_incremental_reconnect.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    assert_eq!(header["uri"], URI);
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pins = header["pins"].as_array().unwrap();
    assert!(pins.contains(&json!([PACKAGE, VERSION, INTEGRITY])));
    for pin in pins {
        let entry = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|key| manifest[key].as_array().unwrap())
            .find(|entry| entry["name"] == pin[0])
            .unwrap();
        assert_eq!(
            *pin,
            json!([entry["name"], entry["version"], entry["integrity"]])
        );
    }
    rows.find(|row| row["name"] == name).unwrap()
}

fn replay(name: &str) {
    let row = fixture(name);
    let doc = document(serde_json::from_value(row["units"].clone()).unwrap());
    let mut view = EditorView::new(EditorState::new(doc));
    let mut client = LspClient::default();
    client.attach(&mut view, URI, "plaintext").unwrap();
    let handshakes = row["handshakes"].as_array().unwrap();
    let mut session = LspSession::new(NonZeroUsize::MIN);
    for (i, handshake) in handshakes.iter().enumerate() {
        let paused = &handshake["paused"];
        let params = paused[0]["params"].as_object().unwrap().clone();
        let (id, initialize) = if i == 0 {
            session.initialize(params)
        } else {
            session.reconnect(params)
        }
        .unwrap();
        assert_eq!(session.server_capabilities(), None);
        if i > 0 {
            let late = handshakes[i - 1]["reply"].clone().try_into().unwrap();
            assert!(matches!(
                session.receive(late),
                Err(RpcError::UnknownResponse(_))
            ));
            assert_eq!(session.state(), LspState::Initializing(id));
        }
        let mut wire = vec![Value::from(initialize)];
        client.connecting().unwrap();
        if i + 1 == handshakes.len() {
            edit(&mut view, 0, "Y");
        }
        wire.extend(client.flush().unwrap());
        check_wire(&wire, paused, "paused");
        assert!(client.flush().unwrap().is_empty());
        client.with_workspace(|ws| {
            let file = ws.file(URI).unwrap();
            assert_eq!(json!(file.version()), handshake["version"]);
            assert_eq!(file.synced(), view.state().text());
            assert!(!file.has_pending_changes());
        });

        let reply = handshake["reply"].clone();
        let LspEvent::Initialized(initialized) =
            session.receive(reply.try_into().unwrap()).unwrap()
        else {
            panic!("expected a successful handshake");
        };
        let mut wire = vec![Value::from(initialized)];
        client
            .connected(session.server_capabilities().unwrap())
            .unwrap();
        wire.extend(client.flush().unwrap());
        check_wire(&wire, &handshake["ready"], "ready");
        assert!(client.flush().unwrap().is_empty());
        if i + 1 < handshakes.len() {
            assert!(session.close().is_empty());
            client.disconnected();
            assert!(client.flush().unwrap().is_empty());
        } else {
            edit(&mut view, 1, "Z");
            check_wire(&client.flush().unwrap(), &row["postReady"], "post-ready");
            assert_eq!(
                client.with_workspace(|ws| ws.file(URI).unwrap().version()),
                2
            );
            drop(view);
            check_wire(&client.flush().unwrap(), &row["close"], "close");
            assert!(client.with_workspace(|ws| ws.files().is_empty()));
            assert!(session.close().is_empty());
            client.disconnected();
            assert!(client.flush().unwrap().is_empty());
            break;
        }
    }
}

#[test]
fn incremental_reconnect_at_1024_units() {
    replay("incremental-reconnect");
}

#[test]
fn incremental_reconnect_below_the_threshold() {
    replay("below-threshold");
}

#[test]
fn reconnect_pre_ready_flush_uses_previous_mode() {
    replay("full-to-incremental");
    replay("incremental-to-full");
}

#[test]
fn reconnect_requires_a_closed_session() {
    let mut session = LspSession::new(NonZeroUsize::MIN);
    assert_eq!(
        session.reconnect(Default::default()),
        Err(RpcError::InvalidSessionState)
    );
    let (id, _) = session.initialize(Default::default()).unwrap();
    assert_eq!(
        session.reconnect(Default::default()),
        Err(RpcError::InvalidSessionState)
    );
    assert_eq!(session.close(), [id]);
    let (next, _) = session.reconnect(Default::default()).unwrap();
    assert_eq!(next.get(), id.get() + 1);
    assert_eq!(session.state(), LspState::Initializing(next));
}

#[test]
fn first_handshake_pre_ready_flush_is_full_text() {
    replay("cold-start");
}

#[test]
fn abort_discards_the_queue_but_keeps_snapshots_and_pending_edits() {
    let mut view = EditorView::new(EditorState::new(document(1024)));
    let mut client = LspClient::default();
    let caps = json!({"textDocumentSync": 2});
    client.attach(&mut view, URI, "plaintext").unwrap();
    client.connected(&caps).unwrap();
    assert_eq!(client.flush().unwrap().len(), 1);
    client.disconnected();

    let mut aborted = LspSession::new(NonZeroUsize::MIN);
    let (id, _) = aborted.initialize(Default::default()).unwrap();
    client.connecting().unwrap();
    edit(&mut view, 0, "Y");
    assert!(client.flush().unwrap().is_empty());
    edit(&mut view, 1, "Z");
    let mapping = client.with_workspace(|ws| ws.workspace_mapping());
    assert!(mapping.get_mapping(URI).is_some());
    assert!(matches!(
        client.connected(&json!({"positionEncoding": "utf-8", "textDocumentSync": 1})),
        Err(LspError::UnsupportedPositionEncoding(_))
    ));
    aborted.abort(id).unwrap();
    assert_eq!(aborted.state(), LspState::Failed);
    client.disconnected();
    assert!(
        aborted
            .receive(RpcMessage::Response {
                id: Some(id.into()),
                outcome: Ok(json!({"capabilities": caps})),
            })
            .is_err()
    );
    assert!(mapping.get_mapping(URI).is_none());
    assert!(client.flush().unwrap().is_empty());
    client.with_workspace(|ws| {
        let file = ws.file(URI).unwrap();
        assert_eq!(file.version(), 1);
        assert!(file.has_pending_changes());
    });

    client.connecting().unwrap();
    assert!(client.flush().unwrap().is_empty());
    client.connected(&caps).unwrap();
    let reopened = json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
        "textDocument": {"uri": URI, "languageId": "plaintext", "version": 1,
            "text": format!("😀Y{}", "x".repeat(1021))}
    }});
    let next = fixture("incremental-reconnect")["postReady"][0].clone();
    assert_eq!(client.flush().unwrap(), [reopened, next]);
    assert!(client.flush().unwrap().is_empty());
}
