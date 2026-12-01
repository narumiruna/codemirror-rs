use std::num::NonZeroUsize;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Transaction,
    lsp::{
        LspClient, LspError,
        rpc::{LspEvent, LspSession, RpcMessage},
    },
    view::EditorView,
};
use serde_json::{Map, Value, json};

const KEPT: &str = "file:///kept.rs";
const CYCLED: &str = "file:///cycled.rs";
const TEMPORARY: &str = "file:///temporary.rs";

fn attach(client: &mut LspClient, uri: &str, doc: &str) -> EditorView<()> {
    let mut view = EditorView::new(EditorState::new(doc));
    client.attach(&mut view, uri, "rust").unwrap();
    view
}

fn insert(view: &mut EditorView<()>, text: &str) {
    let changes = ChangeSet::single(Change::new(0..0, text)).unwrap();
    view.update(Transaction::new(changes), (), |_| (None, ()))
        .unwrap();
}

#[test]
fn initialization_replays_lifecycle_and_explicit_sync_in_order() {
    let mut stock = include_str!("fixtures/lsp_initialization_lifecycle.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let mut check = |name, wire| {
        assert_eq!(
            json!({"name": name, "wire": wire}),
            stock.next().unwrap(),
            "{name}"
        );
    };
    let mut client = LspClient::default();
    let mut kept = attach(&mut client, KEPT, &format!("🦊{}", "x".repeat(1021)));
    let mut first = attach(&mut client, CYCLED, "old");
    insert(&mut kept, "é");
    check("before-connect", client.flush().unwrap());

    // Everything sent to or from our peer is a JSON value in memory.
    let mut rpc = LspSession::new(NonZeroUsize::MIN);
    let (id, initialize) = rpc.initialize(Map::new()).unwrap();
    client.connecting().unwrap();
    let mut initialize = Value::from(initialize);
    initialize.as_object_mut().unwrap().remove("params");
    check("initialize", vec![initialize]);
    check("first-pending-sync", client.flush().unwrap());
    insert(&mut first, "discarded ");
    drop(first);
    drop(attach(&mut client, TEMPORARY, "temporary"));
    let mut reopened = attach(&mut client, CYCLED, "new");
    insert(&mut reopened, "中");
    check("second-pending-sync", client.flush().unwrap());
    insert(&mut kept, "→");

    let result = json!({"capabilities":{"textDocumentSync":2}});
    let LspEvent::Initialized(initialized) = rpc
        .receive(RpcMessage::Response {
            id: Some(id.into()),
            outcome: Ok(result),
        })
        .unwrap()
    else {
        panic!("expected initialized");
    };
    client
        .connected(rpc.server_capabilities().unwrap())
        .unwrap();
    let mut wire = vec![Value::from(initialized)];
    wire.extend(client.flush().unwrap());
    check("initialized-and-flushed", wire);
    check("idle", client.flush().unwrap());
    drop(kept);
    drop(reopened);
    check("close", client.flush().unwrap());
    assert!(stock.next().is_none());
}

#[test]
fn disconnect_during_initialization_discards_the_queue_but_keeps_drafts() {
    let mut client = LspClient::default();
    let mut kept = attach(&mut client, KEPT, "base");
    client.connecting().unwrap();
    assert_eq!(client.connecting(), Err(LspError::AlreadyConnected));
    drop(attach(&mut client, TEMPORARY, "abandoned"));
    insert(&mut kept, "new ");
    assert!(client.flush().unwrap().is_empty());
    insert(&mut kept, "latest ");
    client.disconnected();
    assert!(client.flush().unwrap().is_empty());

    client.connecting().unwrap();
    client.connected(&json!({"textDocumentSync":1})).unwrap();
    assert_eq!(client.connecting(), Err(LspError::AlreadyConnected));
    let wire = client.flush().unwrap();
    assert_eq!(
        wire,
        [
            json!({"jsonrpc":"2.0", "method":"textDocument/didOpen", "params":{
                "textDocument":{"uri":KEPT, "languageId":"rust", "version":1, "text":"new base"}
            }}),
            json!({"jsonrpc":"2.0", "method":"textDocument/didChange", "params":{
                "textDocument":{"uri":KEPT, "version":2}, "contentChanges":[{"text":"latest new base"}]
            }}),
        ]
    );
}
