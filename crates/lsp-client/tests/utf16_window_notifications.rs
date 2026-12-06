use codemirror_lsp_client::{
    LspError, Utf16DocumentWorkspace, Utf16WindowMessage, WindowLogLevel,
    server_window_message_utf16,
};
use codemirror_state::utf16::{EditorSelection, EditorState, Text};
use codemirror_view::view::utf16::{
    EditorView,
    panels::{DialogFocus, PanelPlacement, dialog_panel, panel_groups},
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/utf16_window_notifications.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn actions(action: Option<Utf16WindowMessage>) -> (Value, Value) {
    match action {
        None => (json!([]), json!([])),
        Some(Utf16WindowMessage::Log { level, message }) => {
            let level = match level {
                WindowLogLevel::Error => "error",
                WindowLogLevel::Warning => "warning",
            };
            (json!([]), json!([[level, message]]))
        }
        Some(Utf16WindowMessage::Show {
            target,
            placement,
            focus,
            classes,
            label,
            submit_label,
        }) => (
            json!([{"uri": target.uri(), "top": placement == PanelPlacement::Top,
                "classes": classes, "label": label, "button": submit_label,
                "input": false, "focusUnchanged": focus == DialogFocus::None}]),
            json!([]),
        ),
    }
}

#[test]
fn plans_match_the_pinned_chromium_windows_in_exact_units() {
    let mut rows = rows();
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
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
    let mut workspace = Utf16DocumentWorkspace::default();
    let mut displayed = Vec::new();
    let mut views = Vec::new();
    for row in rows {
        if let Some(i) = row["open"].as_u64() {
            let uri = header["uri"][i as usize].as_str().unwrap();
            let (id, _) = workspace
                .open_file(uri, "plaintext", Text::default())
                .unwrap();
            displayed.push(id);
            views.push(EditorView::new(
                EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap(),
            ));
        }
        if let Some(i) = row["focus"].as_u64() {
            views[i as usize].set_focus(true).unwrap();
        }
        if let Some(i) = row["detach"].as_u64() {
            // Leave an old ID in the caller's list to exercise the lifetime check.
            workspace.close_file(&displayed[i as usize]).unwrap();
        }
        let action = row["method"].as_str().and_then(|method| {
            server_window_message_utf16(
                &workspace,
                &displayed,
                method,
                row["paramsJSON"].as_str().unwrap(),
            )
            .unwrap()
        });
        if let Some(
            action @ Utf16WindowMessage::Show {
                target,
                label,
                classes,
                ..
            },
        ) = &action
        {
            let index = displayed
                .iter()
                .position(|id| id.uri() == target.uri())
                .unwrap();
            let view = &mut views[index];
            for id in displayed.iter().filter(|id| id.uri() != target.uri()) {
                assert!(action.dialog(&workspace, id, view.state()).is_none());
            }
            let request = action
                .dialog(&workspace, &displayed[index], view.state())
                .unwrap();
            let before = view.state().clone();
            let focused = view.focused();
            view.dispatch(&[request.transaction()]).unwrap();
            assert_eq!(view.state().selection(), before.selection());
            assert_eq!(view.state().text(), before.text());
            assert_eq!(view.focused(), focused);
            assert_eq!(panel_groups(view).top[0], request.id.panel_id());
            let dialog = dialog_panel(view, request.id.panel_id()).unwrap();
            assert_eq!(dialog.config().label, *label);
            assert_eq!(
                dialog.config().classes,
                classes.map(|name| name.encode_utf16().collect::<Vec<_>>())
            );
            assert_eq!(dialog.initial_focus(), None);
            assert!(dialog.config().input.is_none());
            assert!(
                dialog
                    .config()
                    .submit_label
                    .iter()
                    .copied()
                    .eq("OK".encode_utf16())
            );
        }
        let (shown, logs) = actions(action);
        assert_eq!(shown, row["shown"], "{}", row["name"]);
        assert_eq!(logs, row["logs"], "{}", row["name"]);
    }
}

#[test]
fn only_current_displayed_lifetimes_and_valid_messages_can_show() {
    let mut workspace = Utf16DocumentWorkspace::default();
    let (old, _) = workspace
        .open_file("file:///memory/same", "plaintext", Text::default())
        .unwrap();
    let pending = server_window_message_utf16(
        &workspace,
        std::slice::from_ref(&old),
        "window/showMessage",
        r#"{"type":1,"message":"\ud800"}"#,
    )
    .unwrap()
    .unwrap();
    let wrong = EditorState::new(
        Text::from_units(&[33]).unwrap(),
        EditorSelection::single(0, 0),
    )
    .unwrap();
    assert!(pending.dialog(&workspace, &old, &wrong).is_none());
    workspace.close_file(&old).unwrap();
    let (reopened, _) = workspace
        .open_file(old.uri(), "plaintext", Text::default())
        .unwrap();
    let state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    assert!(pending.dialog(&workspace, &reopened, &state).is_none());
    let displayed = [old];
    let decode = |method, json| server_window_message_utf16(&workspace, &displayed, method, json);
    assert!(
        decode("window/showMessage", r#"{"type":1,"message":"\ud800"}"#)
            .unwrap()
            .is_none()
    );
    assert!(decode("example/notice", "not json").unwrap().is_none());
    for (params, field) in [
        ("null", "MessageParams.type"),
        (r#"{"type":"1","message":"notice"}"#, "MessageParams.type"),
        (r#"{"type":1,"message":42}"#, "MessageParams.message"),
    ] {
        assert!(
            matches!(decode("window/showMessage", params), Err(LspError::InvalidFormat(got)) if got == field)
        );
    }
}

#[cfg(unix)]
#[test]
#[ignore = "requires NODE set to the path of a local Node.js executable"]
fn stdio_window_notifications_keep_original_params_without_applying_actions() {
    use LosslessTransportEvent::{RawNotification, Transport, WindowNotification};
    use TransportEvent::{Initialized, Message, ProtocolError};
    use codemirror_lsp_client::{
        rpc::{RpcError, RpcMessage},
        transport::{
            EditTransportEvent, LosslessTransportEvent, Program, StdioTransport, TransportEvent,
        },
    };
    use std::{path::Path, time::Duration};

    const WAIT: Duration = Duration::from_secs(5);
    let node = std::fs::canonicalize(std::env::var_os("NODE").expect("set NODE")).unwrap();
    let peer =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/utf16_window_stdio_peer.mjs");
    let mut transport = StdioTransport::spawn(&Program::new(node).arg(peer)).unwrap();
    transport.initialize(Default::default(), WAIT).unwrap();
    let poll =
        |transport: &mut StdioTransport| transport.next_lossless_event(WAIT).unwrap().unwrap();
    assert!(matches!(poll(&mut transport), Transport(Initialized)));
    let mut workspace = Utf16DocumentWorkspace::default();
    let row = |name| rows().find(|row| row["name"] == name).unwrap();
    let (id, _) = workspace
        .open_file("file:///memory/first", "plaintext", Text::default())
        .unwrap();
    let displayed = [id];
    for name in ["error is literal in first view", "warning log"] {
        let expected = row(name);
        let event = poll(&mut transport);
        let WindowNotification {
            method,
            params_json,
        } = event
        else {
            panic!("expected window notification: {event:?}");
        };
        assert_eq!(method, expected["method"]);
        assert_eq!(&*params_json, expected["paramsJSON"].as_str().unwrap());
        let (shown, logs) = actions(
            server_window_message_utf16(&workspace, &displayed, &method, &params_json).unwrap(),
        );
        assert_eq!(
            (shown, logs),
            (expected["shown"].clone(), expected["logs"].clone())
        );
    }
    assert!(
        matches!(poll(&mut transport), Transport(Message(RpcMessage::Request {method, ..})) if method == "window/showMessage")
    );
    assert!(
        matches!(poll(&mut transport), Transport(Message(RpcMessage::Notification {method, ..})) if method == "example/notice")
    );
    let routing = include_str!("fixtures/utf16_notification_routing.jsonl");
    let client = codemirror_lsp_client::Utf16LspClient::default();
    for step in ["custom array", "unknown method"] {
        let expected: Value = routing
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|row| row["step"] == step)
            .unwrap();
        let event = poll(&mut transport);
        let RawNotification {
            method,
            params_json,
        } = event
        else {
            panic!("expected a raw notification: {event:?}");
        };
        let mut seen = Vec::new();
        let mut config = codemirror_lsp_client::Utf16NotificationConfig {
            unhandled: Some(Box::new(|_, method, params| {
                seen.push(json!(["unhandled", method, params]))
            })),
            ..Default::default()
        };
        assert!(
            client
                .receive_notification(&mut config, &[], &method, Some(&params_json))
                .unwrap()
                .is_none()
        );
        drop(config);
        assert_eq!(
            seen,
            vec![
                expected["trace"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap()
                    .clone()
            ],
            "{step}"
        );
    }
    assert!(matches!(
        poll(&mut transport),
        Transport(ProtocolError(RpcError::InvalidMessage("params")))
    ));
    assert!(matches!(
        transport.next_event(WAIT).unwrap(),
        Some(ProtocolError(RpcError::InvalidJson))
    ));
    assert!(
        matches!(transport.next_edit_event(WAIT).unwrap(), Some(EditTransportEvent::Transport(Message(RpcMessage::Notification {method, ..}))) if method == "window/logMessage")
    );
    assert!(transport.shutdown(WAIT).unwrap().success());
}
