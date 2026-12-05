#![cfg(unix)]

use std::{path::Path, time::Duration};

use codemirror_lsp_client::{
    FormattingOptions, LspError, Utf16DocumentWorkspace,
    features::{
        FeatureError, Utf16CompletionDocumentation, Utf16CompletionTrigger,
        completion_request_utf16,
    },
    formatting_request_utf16,
    rpc::{RpcError, RpcId, RpcMessage},
    transport::{LosslessTransportEvent, Program, StdioTransport, TransportError, TransportEvent},
};
use codemirror_state::utf16::{EditorSelection, EditorState, Text};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(5);

#[test]
#[ignore = "requires NODE set to the path of a local Node.js executable"]
fn stdio_completion_replays_pinned_wire_in_node() {
    use LosslessTransportEvent::{Completion, Formatting, Transport};
    use TransportEvent::{Message, ProtocolError, Resolution, TimedOut};
    use Utf16CompletionTrigger::{Character, Invoked};

    let mut rows = include_str!("fixtures/utf16_completion.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let pin = rows.next().unwrap();
    let uri = pin["uri"].as_str().unwrap();
    let raw = rows.next().unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(raw["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let point = raw["point"].as_u64().unwrap() as usize;
    let state = EditorState::new(text.clone(), EditorSelection::single(point, point)).unwrap();
    let mut workspace = Utf16DocumentWorkspace::default();
    let (doc, open) = workspace.open_file(uri, "plaintext", text.clone()).unwrap();
    let prepare = |workspace: &_, trigger| {
        completion_request_utf16(workspace, &doc, &state, point, trigger)
            .unwrap()
            .unwrap()
    };
    let triggered = prepare(&workspace, Character(0xd83d));
    let invoked = prepare(&workspace, Invoked);

    let node = std::fs::canonicalize(std::env::var_os("NODE").expect("set NODE")).unwrap();
    let peer = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/utf16_completion_stdio_peer.mjs");
    let mut connection = StdioTransport::spawn(&Program::new(node).arg(peer)).unwrap();
    assert!(matches!(
        connection.request_utf16_completion(&triggered, WAIT),
        Err(TransportError::Rpc(RpcError::InvalidSessionState))
    ));
    connection.initialize(Default::default(), WAIT).unwrap();
    let poll = |connection: &mut StdioTransport| {
        connection
            .next_lossless_event(WAIT)
            .unwrap()
            .expect("no peer event")
    };
    assert!(matches!(
        poll(&mut connection),
        Transport(TransportEvent::Initialized)
    ));
    connection.notify_utf16_document(&open).unwrap();
    let exact_id = connection
        .request_utf16_completion(&triggered, WAIT)
        .unwrap();
    let format = formatting_request_utf16(
        &workspace,
        &doc,
        FormattingOptions {
            tab_size: 2,
            insert_spaces: true,
        },
    )
    .unwrap();
    let format_id = connection.request_utf16_formatting(&format, WAIT).unwrap();
    let scalar_id = connection
        .request(
            invoked.method(),
            Some(serde_json::from_str(&invoked.params_json()).unwrap()),
            WAIT,
        )
        .unwrap();
    connection.cancel(exact_id).unwrap();
    connection.cancel(exact_id).unwrap();

    let Formatting(reply) = poll(&mut connection) else {
        panic!("expected formatting reply")
    };
    assert_eq!(reply.id, format_id);
    let format_fixture = include_str!("fixtures/lsp_pinned_formatting.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["name"] == "split-pair reply and custom breaks")
        .unwrap();
    assert_eq!(
        json!(reply.outcome.unwrap().unwrap()[0].new_text),
        format_fixture["edits"][0]["newText"]
    );
    assert!(
        matches!(poll(&mut connection), Transport(ProtocolError(RpcError::UnknownResponse(Some(RpcId::String(id))))) if id == exact_id.get().to_string())
    );
    assert!(
        matches!(poll(&mut connection), Transport(Resolution(reply)) if reply.id == scalar_id && reply.outcome == Ok(json!([])))
    );
    let Completion(reply) = poll(&mut connection) else {
        panic!("expected completion reply")
    };
    assert_eq!(reply.id, exact_id);
    assert!(reply.cancel_requested);
    let list = triggered
        .resolve(&workspace, reply.outcome.unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(list.range(&workspace).unwrap(), 14..15);
    assert_eq!(list.items().len(), 2);
    let item = &list.items()[1];
    assert_eq!(json!(item.display_label), raw["options"][1]["display"]);
    assert_eq!(json!(item.filter_label), raw["options"][1]["filter"]);
    assert_eq!(json!(item.insert_text), raw["options"][1]["insert"]);

    let null_id = connection.request_utf16_completion(&invoked, WAIT).unwrap();
    let Completion(reply) = poll(&mut connection) else {
        panic!("expected null completion")
    };
    assert_eq!(reply.id, null_id);
    assert!(!reply.cancel_requested);
    assert!(
        invoked
            .resolve(&workspace, reply.outcome.unwrap())
            .unwrap()
            .is_none()
    );
    let invoked = prepare(&workspace, Invoked);
    let invalid_id = connection.request_utf16_completion(&invoked, WAIT).unwrap();
    assert!(
        matches!(poll(&mut connection), Completion(reply) if reply.id == invalid_id
        && reply.outcome == Err(LspError::InvalidFormat("CompletionItem.label")))
    );
    assert!(
        matches!(connection.cancel(invalid_id), Err(TransportError::Rpc(RpcError::UnknownRequest(id))) if id == invalid_id)
    );
    let held_id = connection
        .request_utf16_completion(&invoked, Duration::from_secs(1))
        .unwrap();
    assert!(
        matches!(poll(&mut connection), Transport(Message(RpcMessage::Notification { method, .. })) if method == "test/held")
    );
    assert!(matches!(poll(&mut connection), Transport(TimedOut(id)) if id == held_id));

    let metadata_id = connection.request_utf16_completion(&invoked, WAIT).unwrap();
    assert!(
        matches!(poll(&mut connection), Transport(ProtocolError(RpcError::UnknownResponse(Some(id)))) if id == RpcId::from(held_id))
    );
    let Completion(reply) = poll(&mut connection) else {
        panic!("expected metadata reply")
    };
    assert_eq!(reply.id, metadata_id);
    let wire = reply.outcome.unwrap().unwrap();
    assert_eq!(
        wire.items[1].additional_text_edits.as_ref().unwrap()[0].new_text,
        "SIDE EDIT".encode_utf16().collect::<Vec<_>>()
    );
    let list = invoked.resolve(&workspace, Some(wire)).unwrap().unwrap();
    let item = &list.items()[0];
    let fixture: Value = serde_json::from_str(
        include_str!("fixtures/utf16_completion_presentation.jsonl")
            .lines()
            .nth(1)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(json!(item.display_label), fixture["option"]["display"]);
    assert_eq!(json!(item.filter_label), fixture["option"]["label"]);
    assert_eq!(json!(item.sort_text), fixture["option"]["sort"]);
    assert_eq!(json!(item.detail), fixture["option"]["detail"]);
    assert_eq!(json!(item.kind), fixture["item"]["kind"]);
    let Some(Utf16CompletionDocumentation::String(documentation)) = &item.documentation else {
        panic!("expected bare documentation")
    };
    assert_eq!(json!(documentation), fixture["documentInput"]["value"]);
    assert_eq!(workspace.file(&doc).unwrap().draft(), &text);

    let stale = prepare(&workspace, Invoked);
    let stale_id = connection.request_utf16_completion(&stale, WAIT).unwrap();
    connection
        .notify_utf16_document(&workspace.close_file(&doc).unwrap())
        .unwrap();
    let (_, reopen) = workspace.open_file(uri, "plaintext", text).unwrap();
    connection.notify_utf16_document(&reopen).unwrap();
    let Completion(reply) = poll(&mut connection) else {
        panic!("expected stale reply")
    };
    assert_eq!(reply.id, stale_id);
    assert_eq!(
        stale
            .resolve(&workspace, reply.outcome.unwrap())
            .unwrap_err(),
        FeatureError::StaleResponse {
            uri: uri.into(),
            requested: 0,
            current: Some(1),
        }
    );
    assert!(connection.shutdown(WAIT).unwrap().success());
}
