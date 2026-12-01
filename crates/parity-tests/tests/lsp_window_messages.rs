//! Pinned LSP window notifications via an in-memory JSON-RPC session.

use std::num::NonZeroUsize;

use codemirror_rs::{
    EditorState, Extension, Transaction,
    lsp::{
        DocumentWorkspace, LspClient, LspError, WindowLogLevel, WindowMessage,
        rpc::{LspEvent, LspSession, RpcMessage},
        server_window_message,
    },
    view::{
        EditorView,
        panels::{DialogContent, DialogFocus, Panel, PanelPlacement, active_panels},
    },
};
use serde_json::{Map, Value, json};

fn dispatch(view: &mut EditorView<()>, transaction: Transaction) {
    view.update(transaction, (), |_| (None, ())).unwrap();
}

fn dialogs(view: &EditorView<()>) -> Vec<Value> {
    active_panels(view.state())
        .iter()
        .map(|panel| {
            let Panel::Dialog(dialog) = panel else {
                panic!("expected a dialog");
            };
            let config = dialog.config();
            assert_eq!(config.focus, DialogFocus::None);
            let DialogContent::Prompt {
                label,
                submit_label,
                input,
            } = &config.content
            else {
                panic!("expected a literal message");
            };
            json!({"classes":config.classes, "top":config.placement == PanelPlacement::Top,
                "label":label, "submit":submit_label, "input":input.is_some()})
        })
        .collect()
}

#[test]
fn replays_pinned_window_message_routing_and_dialog_lifecycle() {
    let mut fixture = include_str!("fixtures/lsp_window_messages.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let meta = fixture.next().unwrap();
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
        meta["package"],
        format!(
            "@codemirror/lsp-client@{}",
            pin["version"].as_str().unwrap()
        )
    );
    let uri = |i| meta["uri"][i].as_str().unwrap();
    let mut client = LspClient::default();
    let mut rpc = LspSession::new(NonZeroUsize::MIN);
    let (initialize, _) = rpc.initialize(Map::new()).unwrap();
    assert!(matches!(
        rpc.receive(RpcMessage::Response {
            id: Some(initialize.into()),
            outcome: Ok(json!({"capabilities": {}})),
        })
        .unwrap(),
        LspEvent::Initialized(_)
    ));
    client
        .connected(rpc.server_capabilities().unwrap())
        .unwrap();

    let mut views: Vec<EditorView<()>> = Vec::new();
    let mut plugins = Vec::new();
    for step in fixture {
        let name = step["name"].as_str().unwrap();
        let index = |field| step[field].as_u64().map(|v| usize::try_from(v).unwrap());
        let mut logs = Vec::new();
        if let Some(i) = index("open") {
            assert_eq!(i, views.len());
            let mut view = EditorView::new(EditorState::new(format!("view {i}")));
            plugins.push(client.attach(&mut view, uri(i), "rust").unwrap());
            views.push(view);
        } else if let Some(i) = index("detach") {
            assert!(views[i].remove_plugin(plugins[i]));
            dispatch(
                &mut views[i],
                Transaction::default().with_effects([Extension::default().reconfigure()]),
            );
        } else if let Some(i) = index("focus") {
            views[i].set_focus(true, ()).unwrap();
        } else if let Some(close) = step["close"].as_array() {
            let number = |i: usize| usize::try_from(close[i].as_u64().unwrap()).unwrap();
            let view = &mut views[number(0)];
            let Panel::Dialog(dialog) = &active_panels(view.state())[number(1)] else {
                panic!("expected an open dialog");
            };
            dispatch(
                view,
                Transaction::default().with_effects([dialog.id().close()]),
            );
        } else {
            let mut message = step["message"].clone();
            message["jsonrpc"] = json!("2.0");
            let LspEvent::Message(message) = rpc.receive(message.try_into().unwrap()).unwrap()
            else {
                panic!("expected a peer message");
            };
            match client
                .with_workspace(|workspace| server_window_message(workspace, &message))
                .unwrap()
            {
                Some(WindowMessage::Log { level, message }) => logs.push(json!([
                    match level {
                        WindowLogLevel::Error => "error",
                        WindowLogLevel::Warning => "warning",
                    },
                    message
                ])),
                Some(WindowMessage::Show {
                    uri: target,
                    dialog,
                }) => {
                    let i = (0..views.len()).find(|&i| uri(i) == target).unwrap();
                    let view = &mut views[i];
                    let selection = view.state().selection().clone();
                    assert!(dialog.transaction.changes().is_empty());
                    dispatch(view, dialog.transaction);
                    assert_eq!(*view.state().selection(), selection);
                }
                None => {}
            }
        }
        assert_eq!(json!(logs), step["logs"], "{name}");
        assert_eq!(
            json!(views.iter().map(dialogs).collect::<Vec<_>>()),
            step["dialogs"],
            "{name}"
        );
        let focused = views
            .iter()
            .position(EditorView::focused)
            .map_or(-1, |i| i as i64);
        assert_eq!(json!(focused), step["focused"], "{name}");
        client.flush().unwrap();
    }
}

#[test]
fn known_window_messages_validate_params_and_only_route_to_attached_editors() {
    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file("opaque:headless", "rust", Default::default())
        .unwrap();
    let decode = |method, params| {
        let message = RpcMessage::notification(method, params).unwrap();
        server_window_message(&workspace, &message)
    };
    for method in ["window/showMessage", "window/logMessage"] {
        for (params, field) in [
            (None, "MessageParams.type"),
            (
                Some(json!({"type":"1", "message":"not a number"})),
                "MessageParams.type",
            ),
            (
                Some(json!({"type":1, "message":42})),
                "MessageParams.message",
            ),
        ] {
            assert!(
                matches!(decode(method, params), Err(LspError::InvalidFormat(actual)) if actual == field)
            );
        }
    }
    assert!(decode("example/other", None).unwrap().is_none());
    assert!(
        decode(
            "window/showMessage",
            Some(json!({"type": 1, "message": "no editor"}))
        )
        .unwrap()
        .is_none()
    );
}
