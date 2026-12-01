//! Configurable notification routing over an in-memory JSON-RPC session.

use std::{cell::RefCell, num::NonZeroUsize};

use codemirror_rs::{
    EditorState,
    lsp::{
        LspClient, LspError, NotificationAction, NotificationConfig, NotificationExtension,
        NotificationHandler, NotificationHandlers, WindowLogLevel, WindowMessage,
        language_server_extensions,
        rpc::{LspEvent, LspSession, RpcMessage},
    },
    view::EditorView,
};
use serde_json::{Map, Value, json};

const LOG: &str = "window/logMessage";
const DIAGNOSTICS: &str = "textDocument/publishDiagnostics";
const CUSTOM: &str = "example/notice";

fn handlers<'a>(
    trace: &'a RefCell<Vec<Value>>,
    uri: &'a str,
    name: &'static str,
    methods: &[&'static str],
) -> NotificationHandlers<'a> {
    methods
        .iter()
        .map(|&method| {
            let callback: Box<NotificationHandler<'a>> = Box::new(move |client, params| {
                // The callback can inspect the editor workspace without a nested borrow.
                assert!(client.with_workspace(|workspace| workspace.file(uri).is_some()));
                trace.borrow_mut().push(json!([name, method, params]));
                method == LOG && params.and_then(|p| p["claim"].as_str()) == Some(name)
            });
            (method.into(), callback)
        })
        .collect()
}

#[test]
fn replays_pinned_configured_notification_precedence() {
    let mut rows = include_str!("fixtures/lsp_notification_handlers.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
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
        meta["package"],
        format!(
            "@codemirror/lsp-client@{}",
            pin["version"].as_str().unwrap()
        )
    );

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
    let mut client = LspClient::default();
    client
        .connected(rpc.server_capabilities().unwrap())
        .unwrap();
    let uri = meta["uri"].as_str().unwrap();
    let mut view = EditorView::<()>::new(EditorState::new(meta["doc"].as_str().unwrap()));
    client.attach(&mut view, uri, "rust").unwrap();
    assert_eq!(client.flush().unwrap()[0]["method"], "textDocument/didOpen");

    let trace = RefCell::new(Vec::new());
    let mut config = NotificationConfig {
        handlers: handlers(&trace, uri, "client", &[LOG, CUSTOM]),
        extensions: vec![
            NotificationExtension::Handlers(handlers(
                &trace,
                uri,
                "first",
                &[LOG, DIAGNOSTICS, CUSTOM],
            )),
            NotificationExtension::LanguageServer(language_server_extensions()),
            NotificationExtension::Handlers(handlers(&trace, uri, "last", &[LOG, DIAGNOSTICS])),
        ],
        unhandled: Some(Box::new(|_, method, params| {
            trace
                .borrow_mut()
                .push(json!(["unhandled", method, params]));
        })),
    };
    for row in rows {
        let mut message = row["message"].clone();
        message["jsonrpc"] = json!("2.0");
        let LspEvent::Message(message) = rpc.receive(message.try_into().unwrap()).unwrap() else {
            panic!("expected a peer message");
        };
        match client.receive_notification(&mut config, &message).unwrap() {
            Some(NotificationAction::Window(WindowMessage::Log { level, message })) => {
                assert_eq!(level, WindowLogLevel::Warning);
                trace.borrow_mut().push(json!(["warning", message]));
            }
            Some(NotificationAction::Diagnostics(publication)) => {
                assert_eq!(publication.uri, uri);
                assert_eq!(publication.version, 0);
                assert!(publication.diagnostics.is_empty());
                trace.borrow_mut().push(json!(["diagnostics"]));
            }
            Some(NotificationAction::Window(WindowMessage::Show { .. })) => {
                panic!("unexpected dialog")
            }
            None => {}
        }
        assert_eq!(
            json!(std::mem::take(&mut *trace.borrow_mut())),
            row["trace"],
            "{}",
            row["name"]
        );
    }
}

#[test]
fn custom_handlers_can_claim_before_stock_parameter_validation() {
    let client = LspClient::default();
    let mut config = NotificationConfig::default();
    let malformed = RpcMessage::notification(LOG, Some(json!({"type": "custom"}))).unwrap();
    assert!(matches!(
        client.receive_notification(&mut config, &malformed),
        Err(LspError::InvalidFormat("MessageParams.type"))
    ));
    config.handlers.insert(LOG.into(), Box::new(|_, _| true));
    assert!(
        client
            .receive_notification(&mut config, &malformed)
            .unwrap()
            .is_none()
    );
}
