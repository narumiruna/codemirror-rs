#![cfg(unix)]

use std::{path::Path, time::Duration};

use codemirror_lsp_client::{
    LspError, Utf16DocumentWorkspace,
    features::{FeatureError, Utf16Documentation, hover_request_utf16},
    rpc::{RequestId, RpcError, RpcId},
    transport::{
        EditTransportEvent, HoverResolution, LosslessTransportEvent, Program, StdioTransport,
        TransportError, TransportEvent,
    },
};
use codemirror_state::utf16::{Change, ChangeSet, Text};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(5);
const MALFORMED: &str = r#"{"contents":[{"kind":"plaintext","value":"\udc00"},false]}"#;

#[test]
#[ignore = "requires NODE set to the path of a local Node.js executable"]
fn stdio_hover_replays_original_pinned_documentation() {
    use LosslessTransportEvent::Transport;
    use TransportEvent::{Initialized, ProtocolError, Resolution};

    let mut rows = include_str!("fixtures/utf16_hover.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let row = rows.next().unwrap();
    assert_eq!(row["name"], "split pair and cross stored break");
    let uri = header["uri"].as_str().unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(header["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let offset = usize::try_from(row["offset"].as_u64().unwrap()).unwrap();
    let mut workspace = Utf16DocumentWorkspace::default();
    let (doc, open) = workspace.open_file(uri, "plaintext", text.clone()).unwrap();
    let prepare = |workspace: &_| {
        hover_request_utf16(workspace, &doc, offset)
            .unwrap()
            .unwrap()
    };
    let request = prepare(&workspace);
    assert_eq!(request.params(), row["request"]["params"]);

    let node = std::fs::canonicalize(std::env::var_os("NODE").expect("set NODE")).unwrap();
    let peer =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/utf16_hover_stdio_peer.mjs");
    let mut transport = StdioTransport::spawn(&Program::new(node).arg(peer)).unwrap();
    assert!(matches!(
        transport.request_utf16_hover(&request, WAIT),
        Err(TransportError::Rpc(RpcError::InvalidSessionState))
    ));
    transport.initialize(Default::default(), WAIT).unwrap();
    assert!(matches!(poll(&mut transport), Transport(Initialized)));
    assert_eq!(
        transport.server_capabilities().unwrap()[request.capability()],
        true
    );
    transport.notify_utf16_document(&open).unwrap();

    let id = transport.request_utf16_hover(&request, WAIT).unwrap();
    let scalar = transport.request("test/scalar", None, WAIT).unwrap();
    transport.cancel(id).unwrap();
    assert!(matches!(poll(&mut transport), Transport(Resolution(reply))
        if reply.id == scalar && reply.outcome == Ok(json!(17))));
    assert!(matches!(poll(&mut transport),
        Transport(ProtocolError(RpcError::UnknownResponse(Some(RpcId::String(got)))))
        if got == id.get().to_string()));
    let reply = hover_reply(&mut transport, id);
    assert!(reply.cancel_requested);
    assert_eq!(&*reply.result_json, row["replyJSON"].as_str().unwrap());
    // Cancellation is advisory. This caller still accepts the matching reply.
    let hover = request
        .resolve_from_json(&workspace, &reply.result_json)
        .unwrap()
        .unwrap();
    assert_eq!(hover.range, Some(2..9));
    assert_eq!((hover.tooltip().pos, hover.tooltip().end), (2, Some(9)));
    let units: Vec<u16> =
        serde_json::from_value(row["reply"]["contents"][0]["value"].clone()).unwrap();
    assert_eq!(hover.contents, [Utf16Documentation::PlainText(units)]);

    let stale = transport.request_utf16_hover(&request, WAIT).unwrap();
    let change = ChangeSet::of(
        text.len(),
        [Change::new(0..0, Text::from_lines(&[&[0xd800]]).unwrap())],
    )
    .unwrap();
    workspace.record_change(&doc, &text, &change).unwrap();
    let changed = workspace.file(&doc).unwrap().draft().clone();
    let undo = ChangeSet::of(changed.len(), [Change::new(0..1, Text::default())]).unwrap();
    workspace.record_change(&doc, &changed, &undo).unwrap();
    assert_eq!(workspace.file(&doc).unwrap().draft(), &text);
    let reply = hover_reply(&mut transport, stale);
    assert_eq!(&*reply.result_json, MALFORMED);
    assert!(matches!(
        request.resolve_from_json(&workspace, &reply.result_json),
        Err(FeatureError::StaleResponse { .. })
    ));

    let fresh = prepare(&workspace);
    let id = transport.request_utf16_hover(&fresh, WAIT).unwrap();
    let reply = hover_reply(&mut transport, id);
    assert_eq!(
        fresh
            .resolve_from_json(&workspace, &reply.result_json)
            .unwrap_err(),
        LspError::InvalidFormat("Hover.contents").into()
    );

    let id = transport.request_utf16_hover(&fresh, WAIT).unwrap();
    let reply = hover_reply(&mut transport, id);
    assert!(!reply.cancel_requested);
    assert_eq!(&*reply.result_json, "null");
    assert_eq!(
        request.resolve_from_json(&workspace, &reply.result_json),
        Ok(None)
    );

    let id = transport.request_utf16_hover(&fresh, WAIT).unwrap();
    // The old poll still uses scalar JSON for hover. The same pinned
    // response that succeeded above cannot preserve an isolated unit here.
    assert!(matches!(
        transport.next_edit_event(WAIT).unwrap(),
        Some(EditTransportEvent::Transport(ProtocolError(
            RpcError::InvalidJson
        )))
    ));
    assert!(matches!(transport.next_edit_event(WAIT).unwrap(),
        Some(EditTransportEvent::Transport(Resolution(reply))) if reply.id == id && reply.outcome == Ok(Value::Null)));
    assert!(transport.shutdown(WAIT).unwrap().success());
}

fn poll(transport: &mut StdioTransport) -> LosslessTransportEvent {
    transport
        .next_lossless_event(WAIT)
        .unwrap()
        .expect("no peer event")
}

fn hover_reply(transport: &mut StdioTransport, id: RequestId) -> HoverResolution {
    let event = poll(transport);
    let LosslessTransportEvent::Hover(reply) = event else {
        panic!("expected hover reply: {event:?}");
    };
    assert_eq!(reply.id, id);
    reply
}
