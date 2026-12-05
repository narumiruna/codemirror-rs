#![cfg(unix)]

use std::{path::Path, time::Duration};

use codemirror_lsp_client::{
    LspError, Utf16DocumentWorkspace,
    features::FeatureError,
    rpc::{FrameError, RequestId, RpcError, RpcId, RpcMessage},
    signature::{Utf16SignatureEffect, Utf16SignatureTrigger as Trigger, signature_request_utf16},
    transport::{
        EditTransportEvent, LosslessTransportEvent, Program, SignatureResolution, StdioTransport,
        TransportError, TransportEvent,
    },
};
use codemirror_state::utf16::{EditorSelection, EditorState, Text, TransactionSpec};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(5);
const EXTENSION: &str =
    r#", "activeSignature":null, "extension":{"isolated":"\uDC00","unset":null}}"#;
const MALFORMED: &str = r#"{"signatures":[{"label":false}],"extra":"\ud800"}"#;

#[test]
#[ignore = "requires NODE set to the path of a local Node.js executable"]
fn stdio_signature_replays_pinned_wire_in_node() {
    use LosslessTransportEvent::Transport;
    use TransportEvent::{Initialized, ProtocolError, Resolution, TimedOut};
    use Utf16SignatureEffect::{Clear, Show};

    let rows: Vec<Value> = include_str!("fixtures/utf16_signature.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let row = |name| rows.iter().find(|row| row["name"] == name).unwrap();
    let uri = rows[0]["uri"].as_str().unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(rows[1]["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let caret = rows[1]["caret"].as_u64().unwrap() as usize;
    let selection = EditorSelection::single(caret, caret);
    let state = EditorState::new(text.clone(), selection.clone()).unwrap();
    let mut workspace = Utf16DocumentWorkspace::default();
    let (doc, open) = workspace.open_file(uri, "plaintext", text.clone()).unwrap();
    let invoke = |workspace: &_, doc: &_| {
        signature_request_utf16(workspace, doc, caret, Trigger::Invoked, None)
            .unwrap()
            .unwrap()
    };
    let request = invoke(&workspace, &doc);

    let node = std::fs::canonicalize(std::env::var_os("NODE").expect("set NODE")).unwrap();
    let peer =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/utf16_signature_stdio_peer.mjs");
    let mut connection = StdioTransport::spawn(&Program::new(node).arg(peer)).unwrap();
    for initialize in [false, true] {
        if initialize {
            assert_eq!(
                connection
                    .initialize(Default::default(), WAIT)
                    .unwrap()
                    .get(),
                1
            );
        }
        assert!(matches!(
            connection.request_utf16_signature(&request, WAIT),
            Err(TransportError::Rpc(RpcError::InvalidSessionState))
        ));
    }
    assert!(matches!(poll(&mut connection), Transport(Initialized)));
    assert!(connection.server_capabilities().unwrap()[request.capability()].is_object());

    let oversized = signature_request_utf16(
        &workspace,
        &doc,
        caret,
        Trigger::Character(vec![0xd800; (8 * 1024 * 1024) / 6]),
        None,
    )
    .unwrap()
    .unwrap();
    assert!(matches!(
        connection.request_utf16_signature(&oversized, WAIT),
        Err(TransportError::Frame(FrameError::BodyTooLarge))
    ));
    connection.notify_utf16_document(&open).unwrap();
    // `initialized`, didOpen, and these six notifications fill the queue.
    for _ in 0..6 {
        connection.notify("test/padding", None).unwrap();
    }
    let request = invoke(&workspace, &doc);
    assert!(matches!(
        connection.request_utf16_signature(&request, WAIT),
        Err(TransportError::QueueFull)
    ));
    expect_notice(&mut connection, "test/ready");

    let id = connection.request_utf16_signature(&request, WAIT).unwrap();
    assert_eq!(id.get(), 4); // Failed enqueues consume IDs but send no frames.
    let scalar = connection
        .request(
            request.method(),
            Some(serde_json::from_str(&request.params_json()).unwrap()),
            WAIT,
        )
        .unwrap();
    connection.cancel(id).unwrap();
    connection.cancel(id).unwrap();
    assert!(matches!(
        poll(&mut connection),
        Transport(ProtocolError(RpcError::UnknownResponse(Some(RpcId::String(got)))))
        if got == id.get().to_string()
    ));
    assert!(matches!(
        poll(&mut connection),
        Transport(ProtocolError(RpcError::InvalidJson))
    ));
    assert!(matches!(poll(&mut connection), Transport(Resolution(reply))
        if reply.id == scalar && reply.outcome == Ok(json!({"signatures": []}))));
    let raw = signature_reply(&mut connection, id);
    assert!(raw.cancel_requested);
    assert!(
        matches!(connection.cancel(id), Err(TransportError::Rpc(RpcError::UnknownRequest(got))) if got == id)
    );
    let seed = row("tuple inside pair and raw docs");
    let seed_json = seed["resultJSON"]
        .as_str()
        .unwrap()
        .strip_suffix('}')
        .unwrap();
    assert_eq!(&*raw.result_json, format!("{seed_json}{EXTENSION}"));
    // Cancellation is advisory. This caller chooses to accept the success.
    let Show(plan) = request
        .resolve_from_json(&workspace, &raw.result_json, None)
        .unwrap()
    else {
        panic!("expected signature plan")
    };
    assert_eq!(plan.anchor(&workspace).unwrap(), caret);
    assert_eq!(plan.highlight(), Some(3..4));
    assert_eq!(json!(plan.signature().label), seed["plan"]["label"]);
    let shown = plan.next_signature();
    assert_eq!(shown.active_index(), 1);

    let offset = row("selection debounce from second stored line")["sent"]["sourceOffset"]
        .as_u64()
        .unwrap() as usize;
    let retrigger = signature_request_utf16(
        &workspace,
        &doc,
        offset,
        Trigger::Character(vec![0xdc00]),
        Some(&shown),
    )
    .unwrap()
    .unwrap();
    let id = connection
        .request_utf16_signature(&retrigger, WAIT)
        .unwrap();
    let raw = signature_reply(&mut connection, id);
    assert!(!raw.cancel_requested);
    assert_eq!(&*raw.result_json, "null");
    assert!(matches!(
        retrigger.resolve_from_json(&workspace, &raw.result_json, Some(&shown)),
        Ok(Clear)
    ));

    let stale = invoke(&workspace, &doc);
    let stale_id = connection.request_utf16_signature(&stale, WAIT).unwrap();
    let update = EditorView::new(state)
        .dispatch(&[TransactionSpec {
            selection: Some(&selection), // Explicitly setting the same caret still invalidates.
            ..TransactionSpec::default()
        }])
        .unwrap();
    workspace.record_view_update(&doc, &update).unwrap();
    let raw = signature_reply(&mut connection, stale_id);
    assert_eq!(&*raw.result_json, MALFORMED);
    assert!(matches!(
        stale.resolve_from_json(&workspace, &raw.result_json, None),
        Err(FeatureError::StaleResponse { .. })
    ));

    let current = invoke(&workspace, &doc);
    let id = connection.request_utf16_signature(&current, WAIT).unwrap();
    let raw = signature_reply(&mut connection, id);
    assert_eq!(
        current
            .resolve_from_json(&workspace, &raw.result_json, None)
            .unwrap_err(),
        LspError::InvalidFormat("SignatureInformation.label").into()
    );

    let held = connection
        .request_utf16_signature(&invoke(&workspace, &doc), Duration::from_secs(1))
        .unwrap();
    expect_notice(&mut connection, "test/held");
    assert!(matches!(poll(&mut connection), Transport(TimedOut(id)) if id == held));
    let request = invoke(&workspace, &doc);
    let rejected = connection.request_utf16_signature(&request, WAIT).unwrap();
    assert!(matches!(
        poll(&mut connection),
        Transport(ProtocolError(RpcError::InvalidJson))
    ));
    assert!(
        matches!(poll(&mut connection), Transport(ProtocolError(RpcError::UnknownResponse(Some(id)))) if id == RpcId::from(held))
    );
    assert!(matches!(poll(&mut connection), Transport(Resolution(reply))
        if reply.id == rejected && reply.outcome.as_ref().is_err_and(|error| error.code == -32800)));

    let old = connection.request_utf16_signature(&request, WAIT).unwrap();
    connection
        .notify_utf16_document(&workspace.close_file(&doc).unwrap())
        .unwrap();
    let (reopened, open) = workspace.open_file(uri, "plaintext", text).unwrap();
    connection.notify_utf16_document(&open).unwrap();
    let raw = signature_reply(&mut connection, old);
    assert!(matches!(
        request.resolve_from_json(&workspace, &raw.result_json, None),
        Err(FeatureError::StaleResponse { .. })
    ));

    let id = connection
        .request_utf16_signature(&invoke(&workspace, &reopened), WAIT)
        .unwrap();
    assert!(matches!(connection.next_edit_event(WAIT).unwrap(),
        Some(EditTransportEvent::Transport(Resolution(reply))) if reply.id == id && reply.outcome == Ok(Value::Null)));
    assert!(connection.shutdown(WAIT).unwrap().success());
}

fn poll(connection: &mut StdioTransport) -> LosslessTransportEvent {
    connection
        .next_lossless_event(WAIT)
        .unwrap()
        .expect("no peer event")
}

fn signature_reply(connection: &mut StdioTransport, id: RequestId) -> SignatureResolution {
    let event = poll(connection);
    let LosslessTransportEvent::Signature(reply) = event else {
        panic!("expected signature reply: {event:?}");
    };
    assert_eq!(reply.id, id);
    reply
}

fn expect_notice(connection: &mut StdioTransport, method: &str) {
    let event = poll(connection);
    assert!(
        matches!(&event,
        LosslessTransportEvent::Transport(TransportEvent::Message(RpcMessage::Notification { method: got, .. }))
        if got == method),
        "{event:?}"
    );
}
