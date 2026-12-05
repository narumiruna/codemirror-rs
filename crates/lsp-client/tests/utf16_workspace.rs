use std::ops::Range as Units;

use codemirror_lsp_client::lsp::{
    LspError, Position, Range, SyncKind, Utf16ContentChange, Utf16DocumentEvent, Utf16DocumentId,
    Utf16DocumentWorkspace, Utf16TextEdit,
};
use codemirror_state::utf16::{
    Change, ChangePermission, ChangeSet, ChangeSpec, EditorSelection, EditorState, StateConfig,
    Text, TextInput, TransactionChanges, TransactionSpec,
};
use serde_json::{Value, json};

const A: &str = "file:///memory/a.txt";
const B: &str = "file:///memory/b.txt";

#[test]
fn notification_json_matches_pinned_peer() {
    check_lifecycle(|step, events, expected| {
        let wire: Vec<_> = events.iter().map(Utf16DocumentEvent::to_json).collect();
        assert_eq!(json!(wire), *expected, "{step}");
    });
}

fn check_lifecycle(mut check_wire: impl FnMut(&str, &[Utf16DocumentEvent], &Value)) {
    let mut rows = include_str!("fixtures/utf16_workspace.jsonl").lines();
    let mut capture = |step,
                       events: Vec<Utf16DocumentEvent>,
                       workspace: &Utf16DocumentWorkspace,
                       ids: &[&Utf16DocumentId]| {
        let files: Vec<_> = ids
            .iter()
            .map(|id| {
                let file = workspace.file(id).unwrap();
                json!([
                    id.uri(),
                    file.version(),
                    pack_lines(file.synced()),
                    pack_lines(file.draft())
                ])
            })
            .collect();
        let expected: Value = serde_json::from_str(rows.next().unwrap()).unwrap();
        assert_eq!(expected["step"], step);
        assert_eq!(json!(files), expected["files"], "{step}");
        check_wire(step, &events, &expected["wire"]);
    };
    let mut last_line = vec![b'x' as u16; 1016];
    last_line[0] = b'b' as u16;
    let initial = Text::from_lines(&[&[97, 0xd83d, 0xde00, 0xd800, 13, 10], &last_line]).unwrap();
    let mut a = state(&initial, StateConfig::new(&[124, 124], false));
    let mut b = state(
        &Text::from_lines(&[&[122, 0xdc00]]).unwrap(),
        StateConfig::new(&[124, 124], false),
    );
    let mut workspace = Utf16DocumentWorkspace::default();
    let (a_id, a_open) = workspace
        .open_file(A, "plaintext", initial.clone())
        .unwrap();
    let (b_id, b_open) = workspace
        .open_file(B, "plaintext", b.text().clone())
        .unwrap();
    let both = [&a_id, &b_id];
    let kind = SyncKind::Incremental;
    capture("open", vec![a_open, b_open], &workspace, &both);

    accept(
        &mut workspace,
        &b_id,
        &mut b,
        TransactionSpec {
            selection: Some(&EditorSelection::single(1, 1)),
            ..TransactionSpec::default()
        },
    );
    capture("idle", workspace.sync(kind).unwrap(), &workspace, &both);
    let plan = workspace
        .file(&b_id)
        .unwrap()
        .formatting_edits(0, &b, &[edit(1, 2, &[0xd800, 124, 124, 122])])
        .unwrap()
        .unwrap();
    accept(&mut workspace, &b_id, &mut b, plan.as_spec());
    record(&mut workspace, &a_id, &mut a, 2..3, &[81, 124, 124]);
    record(&mut workspace, &a_id, &mut a, 8..9, &[0xdc00]);
    capture("queued", vec![], &workspace, &both);
    assert_eq!(a.text().len(), 1024);
    capture(
        "incremental-and-full",
        workspace.sync(kind).unwrap(),
        &workspace,
        &both,
    );

    record(&mut workspace, &a_id, &mut a, 0..0, &[33]);
    record(&mut workspace, &a_id, &mut a, 0..1, &[]);
    capture(
        "cancelled",
        workspace.sync(kind).unwrap(),
        &workspace,
        &both,
    );
    record(&mut workspace, &a_id, &mut a, 1023..1024, &[]);
    record(&mut workspace, &b_id, &mut b, 0..1, &[122]);
    capture(
        "below-cutoff-and-equal-replacement",
        workspace.sync(kind).unwrap(),
        &workspace,
        &both,
    );

    record(&mut workspace, &a_id, &mut a, 0..0, &[63]);
    let closed = workspace.close_file(&a_id).unwrap();
    let (reopened, opened) = workspace.open_file(A, "plaintext", initial).unwrap();
    let both = [&b_id, &reopened];
    capture("reopen", vec![closed, opened], &workspace, &both);
    capture(
        "idle-after-reopen",
        workspace.sync(kind).unwrap(),
        &workspace,
        &both,
    );
    let closed = [
        workspace.close_file(&reopened).unwrap(),
        workspace.close_file(&b_id).unwrap(),
    ];
    capture("close", closed.into(), &workspace, &[]);

    let mut controls: Vec<u16> = (0..32).collect();
    controls.extend([34, 92, 0x2028, 0x2029, 0xdbff, 0xdfff, 0xd800]);
    let doc = Text::from_lines(&[&controls, &[0xdc00]]).unwrap();
    let (id, event) = workspace
        .open_file("file:///memory/é\"\\\t.txt", "x-é\"\\\0", doc)
        .unwrap();
    capture("escaping-open", vec![event], &workspace, &[&id]);
    let event = workspace.close_file(&id).unwrap();
    capture("escaping-close", vec![event], &workspace, &[]);
    assert!(rows.next().is_none());
}

#[test]
fn only_scalar_document_text_round_trips_through_rpc_message() {
    use codemirror_lsp_client::lsp::rpc::{RpcError, RpcMessage};

    for (text, scalar) in [(vec![0xd83d, 0xde00], true), (vec![0xd800], false)] {
        let event = Utf16DocumentEvent::DidOpen {
            uri: A.into(),
            language_id: "plaintext".into(),
            version: 0,
            text,
        };
        let decoded = RpcMessage::from_json(event.to_json().as_bytes());
        if scalar {
            let RpcMessage::Notification { method, params } = decoded.unwrap() else {
                panic!("expected document notification");
            };
            assert_eq!(method, "textDocument/didOpen");
            assert_eq!(params.unwrap()["textDocument"]["text"], "😀");
        } else {
            assert_eq!(decoded, Err(RpcError::InvalidJson));
        }
    }
}

#[cfg(unix)]
#[test]
#[ignore = "requires NODE set to the path of a local Node.js executable"]
fn stdio_frames_match_pinned_peer_in_node() {
    use std::{path::Path, sync::Arc, time::Duration};

    use codemirror_lsp_client::lsp::{
        FormattingOptions, Utf16RenameRequest, Utf16WorkspaceEdit, formatting_request_utf16,
        rename_request_utf16,
        rpc::{FrameError, LspState, RpcError, RpcId, RpcMessage},
        transport::{EditTransportEvent, Program, StdioTransport, TransportError, TransportEvent},
    };

    const WAIT: Duration = Duration::from_secs(5);
    let node = std::fs::canonicalize(std::env::var_os("NODE").expect("set NODE")).unwrap();
    let peer = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/utf16_stdio_peer.mjs");
    let mut connection = StdioTransport::spawn(&Program::new(node).arg(peer)).unwrap();
    let rename_fixture: Value = serde_json::from_str(
        include_str!("fixtures/lsp_utf16_rename.jsonl")
            .lines()
            .nth(1)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(rename_fixture["case"], "exact");
    let origin = &rename_fixture["docs"][0];
    let lines: Vec<Vec<u16>> = serde_json::from_value(origin["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let word_chars: Arc<[u16]> =
        serde_json::from_value::<Vec<u16>>(rename_fixture["wordChars"].clone())
            .unwrap()
            .into();
    let editor = EditorState::new_with_config(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        StateConfig::new(&[124, 124], false)
            .with_word_characters(move |_, _| Some(word_chars.clone())),
    )
    .unwrap();
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace
        .open_file(origin["uri"].as_str().unwrap(), "plaintext", text)
        .unwrap();
    let name: Vec<u16> = serde_json::from_value(rename_fixture["name"].clone()).unwrap();
    let caret = serde_json::from_value(rename_fixture["caret"].clone()).unwrap();
    let rename = rename_request_utf16(&workspace, &id, &editor, caret, &name)
        .unwrap()
        .unwrap();
    assert!(matches!(
        connection.request_utf16_rename(&rename, WAIT),
        Err(TransportError::Rpc(RpcError::InvalidSessionState))
    ));
    let close = Utf16DocumentEvent::DidClose { uri: A.into() };
    assert_invalid(&mut connection, &close);
    let initialization = connection.initialize(Default::default(), WAIT).unwrap();
    assert_invalid(&mut connection, &close);
    assert_eq!(connection.state(), LspState::Initializing(initialization));
    assert!(matches!(next(&mut connection), TransportEvent::Initialized));

    let request = connection.request("test/state", None, WAIT).unwrap();
    let oversized = Utf16DocumentEvent::DidOpen {
        uri: A.into(),
        language_id: "plaintext".into(),
        version: 0,
        // Fits in units, but not as six-byte isolated surrogate escapes plus JSON.
        text: vec![0xd800; (8 * 1024 * 1024) / 6],
    };
    assert!(matches!(
        connection.notify_utf16_document(&oversized),
        Err(TransportError::Frame(FrameError::BodyTooLarge))
    ));
    let oversized_name = vec![0xd800; (8 * 1024 * 1024) / 6];
    let oversized_rename = rename_request_utf16(&workspace, &id, &editor, caret, &oversized_name)
        .unwrap()
        .unwrap();
    assert!(matches!(
        connection.request_utf16_rename(&oversized_rename, WAIT),
        Err(TransportError::Frame(FrameError::BodyTooLarge))
    ));
    assert_eq!(connection.state(), LspState::Ready);
    assert_eq!(
        connection.server_capabilities(),
        Some(
            &json!({"textDocumentSync": 2, "renameProvider": true, "documentFormattingProvider": true})
        )
    );
    // initialized + the pending request + six scalar notifications fill the queue.
    for _ in 0..6 {
        connection.notify("test/padding", None).unwrap();
    }
    assert!(matches!(
        connection.notify_utf16_document(&close),
        Err(TransportError::QueueFull)
    ));
    assert!(matches!(
        connection.request_utf16_rename(&rename, WAIT),
        Err(TransportError::QueueFull)
    ));
    assert!(
        matches!(next(&mut connection), TransportEvent::Resolution(reply)
        if reply.id == request && reply.outcome == Ok(json!(true)))
    );
    let rename_id = connection.request_utf16_rename(&rename, WAIT).unwrap();
    assert!(
        matches!(next(&mut connection), TransportEvent::Resolution(reply)
        if reply.id == rename_id && reply.outcome == Ok(Value::Null))
    );

    check_edit_replies(&mut connection, &rename, &rename_fixture);

    check_lifecycle(|step, events, _| {
        for event in events {
            connection.notify_utf16_document(event).unwrap();
        }
        for _ in events {
            let ack = next(&mut connection);
            assert!(
                matches!(&ack, TransportEvent::Message(RpcMessage::Notification { method, .. })
                if method == "test/checked"),
                "{step}: {ack:?}"
            );
        }
    });
    assert!(connection.shutdown(WAIT).unwrap().success());

    fn check_edit_replies(
        connection: &mut StdioTransport,
        rename: &Utf16RenameRequest,
        fixture: &Value,
    ) {
        use EditTransportEvent::{Formatting, Rename, Transport};
        use TransportEvent::{Message, ProtocolError, Resolution, TimedOut};

        let poll = |connection: &mut StdioTransport| {
            connection
                .next_edit_event(WAIT)
                .unwrap()
                .expect("no edit peer event")
        };
        let exact = connection.request_utf16_rename(rename, WAIT).unwrap();
        connection.cancel(exact).unwrap();
        connection.cancel(exact).unwrap(); // The peer expects just one cancellation.
        let scalar = connection.request("test/state", None, WAIT).unwrap();
        assert!(matches!(poll(connection), Transport(Resolution(reply))
            if reply.id == scalar && reply.outcome == Ok(json!(true))));
        let Rename(reply) = poll(connection) else {
            panic!("expected typed rename reply")
        };
        assert_eq!(reply.id, exact);
        assert!(reply.cancel_requested);
        let Some(Utf16WorkspaceEdit::Changes(changes)) = reply.outcome.unwrap() else {
            panic!("expected workspace changes")
        };
        let expected = fixture["response"]["changes"].as_object().unwrap();
        assert_eq!(changes.len(), expected.len());
        for (uri, edits) in changes {
            check_edits(&edits, &expected[&uri]);
        }

        let null = connection.request_utf16_rename(rename, WAIT).unwrap();
        assert!(matches!(poll(connection), Rename(reply)
            if reply.id == null && !reply.cancel_requested && reply.outcome == Ok(None)));
        let held = connection
            .request_utf16_rename(rename, Duration::from_secs(1))
            .unwrap();
        assert!(
            matches!(poll(connection), Transport(Message(RpcMessage::Notification { method, .. }))
            if method == "test/held")
        );
        assert!(matches!(poll(connection), Transport(TimedOut(id)) if id == held));
        let scalar = connection.request("test/state", None, WAIT).unwrap();
        assert!(
            matches!(poll(connection), Transport(ProtocolError(RpcError::UnknownResponse(Some(id))))
            if id == RpcId::from(held))
        );
        assert!(matches!(poll(connection), Transport(Resolution(reply))
            if reply.id == scalar && reply.outcome == Ok(json!(true))));

        let rejected = connection.request_utf16_rename(rename, WAIT).unwrap();
        for expected in [
            RpcError::InvalidJson,
            RpcError::InvalidJson,
            RpcError::InvalidMessage("jsonrpc"),
            RpcError::InvalidMessage("expected either result or error"),
            RpcError::InvalidMessage("response has no id"),
            RpcError::UnknownResponse(Some(RpcId::String(rejected.get().to_string()))),
            RpcError::InvalidMessage("error.code"),
        ] {
            let event = poll(connection);
            assert!(
                matches!(&event, Transport(ProtocolError(error)) if error == &expected),
                "{event:?}"
            );
        }
        assert!(
            matches!(poll(connection), Transport(Message(RpcMessage::Request { id, method, .. }))
            if id == RpcId::from(rejected) && method == "test/peer")
        );
        let Transport(Resolution(reply)) = poll(connection) else {
            panic!("expected peer error")
        };
        assert_eq!(reply.id, rejected);
        let error = reply.outcome.unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str(), error.data),
            (-32800, "cancelled", Some(json!({"reason": "test"})))
        );

        let unsupported = connection.request_utf16_rename(rename, WAIT).unwrap();
        assert!(
            matches!(poll(connection), Rename(reply) if reply.id == unsupported
            && reply.outcome == Err(LspError::UnsupportedWorkspaceEdit("resource operations")))
        );
        assert!(
            matches!(connection.cancel(unsupported), Err(TransportError::Rpc(RpcError::UnknownRequest(id)))
            if id == unsupported)
        );

        let fixture = include_str!("fixtures/lsp_pinned_formatting.jsonl")
            .lines()
            .map(|row| serde_json::from_str::<Value>(row).unwrap())
            .find(|row| row["name"] == "split-pair reply and custom breaks")
            .unwrap();
        let uri = fixture["params"]["textDocument"]["uri"].as_str().unwrap();
        let mut workspace = Utf16DocumentWorkspace::default();
        let (doc, _) = workspace
            .open_file(uri, "plaintext", Text::default())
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
        let exact = connection.request_utf16_formatting(&format, WAIT).unwrap();
        let Formatting(reply) = poll(connection) else {
            panic!("expected typed formatting reply")
        };
        assert_eq!(reply.id, exact);
        check_edits(&reply.outcome.unwrap().unwrap(), &fixture["edits"]);
        let null = connection.request_utf16_formatting(&format, WAIT).unwrap();
        assert!(
            matches!(poll(connection), Formatting(reply) if reply.id == null && reply.outcome == Ok(None))
        );

        // Selection is by pending ID, not method name. The same reply is not
        // valid scalar JSON when the request used the plain scalar API.
        let scalar = connection
            .request(format.method(), Some(format.params().clone()), WAIT)
            .unwrap();
        assert!(matches!(
            poll(connection),
            Transport(ProtocolError(RpcError::InvalidJson))
        ));
        assert!(matches!(poll(connection), Transport(Resolution(reply))
            if reply.id == scalar && reply.outcome == Ok(json!([]))));
    }

    fn check_edits(edits: &[Utf16TextEdit], expected: &Value) {
        let expected = expected.as_array().unwrap();
        assert_eq!(edits.len(), expected.len());
        for (edit, expected) in edits.iter().zip(expected) {
            assert_eq!(edit.range, Range::try_from(&expected["range"]).unwrap());
            assert_eq!(json!(edit.new_text), expected["newText"]);
        }
    }

    fn assert_invalid(connection: &mut StdioTransport, event: &Utf16DocumentEvent) {
        assert!(matches!(
            connection.notify_utf16_document(event),
            Err(TransportError::Rpc(RpcError::InvalidSessionState))
        ));
    }

    fn next(connection: &mut StdioTransport) -> TransportEvent {
        connection.next_event(WAIT).unwrap().expect("no peer event")
    }
}

#[test]
fn invalid_starts_and_stale_ids_leave_pending_changes_in_place() {
    let initial = Text::from_lines(&[&[0xd800], &[0xdc00]]).unwrap();
    let mut workspace = Utf16DocumentWorkspace::default();
    let (old, _) = workspace
        .open_file(A, "plaintext", initial.clone())
        .unwrap();
    assert!(matches!(workspace.open_file(A, "other", Text::default()),
        Err(LspError::DocumentAlreadyOpen(uri)) if uri == A));
    workspace.close_file(&old).unwrap();
    let (id, _) = workspace
        .open_file(A, "plaintext", initial.clone())
        .unwrap();
    let mut other = Utf16DocumentWorkspace::default();
    let (other_old, _) = other.open_file(A, "plaintext", initial.clone()).unwrap();
    other.close_file(&other_old).unwrap();
    let (foreign, _) = other.open_file(A, "plaintext", initial.clone()).unwrap();
    assert_eq!(
        other.file(&foreign).unwrap().version(),
        workspace.file(&id).unwrap().version()
    );
    let replacement = Text::from_lines(&[&[0xdbff]]).unwrap();
    let changes = ChangeSet::of(initial.len(), [Change::new(0..1, replacement)]).unwrap();
    for stale in [&old, &foreign] {
        let missing = Err(LspError::MissingDocument(A.into()));
        assert!(workspace.file(stale).is_none());
        assert_eq!(workspace.close_file(stale), missing);
        assert_eq!(
            workspace.record_change(stale, &initial, &changes),
            Err(LspError::MissingDocument(A.into()))
        );
    }
    workspace.record_change(&id, &initial, &changes).unwrap();
    let draft = changes.apply(&initial).unwrap();
    let wrong_lines = Text::from_lines(&[&draft.to_units()]).unwrap();
    assert_eq!(wrong_lines.to_units(), draft.to_units());
    let noop = ChangeSet::of(draft.len(), []).unwrap();
    let wrong_length = ChangeSet::of(draft.len() + 1, []).unwrap();
    for (start, accepted) in [
        (&initial, &noop),
        (&wrong_lines, &noop),
        (&draft, &wrong_length),
    ] {
        assert_eq!(
            workspace.record_change(&id, start, accepted),
            Err(LspError::InvalidChangeSet)
        );
        let file = workspace.file(&id).unwrap();
        assert_eq!(file.version(), 1);
        assert_eq!(file.synced(), &initial);
        assert_eq!(file.draft(), &draft);
        assert!(file.has_pending_changes());
    }
    assert_eq!(
        workspace.sync(SyncKind::Full).unwrap(),
        [Utf16DocumentEvent::DidChange {
            uri: A.into(),
            version: 2,
            content_changes: vec![Utf16ContentChange {
                range: None,
                text: vec![0xdbff, 10, 0xdc00]
            }],
        }]
    );
}

#[test]
fn formatting_uses_pending_edits_but_only_accepted_changes_sync() {
    let initial = Text::from_lines(&[&[97, 98, 99, 100, 101, 102, 103]]).unwrap();
    let mut current = state(
        &initial,
        StateConfig::default().with_change_filter(|_, plan| {
            if plan.is_user_event("format") {
                ChangePermission::Reject
            } else {
                ChangePermission::Allow
            }
        }),
    );
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace
        .open_file(A, "plaintext", initial.clone())
        .unwrap();
    record(&mut workspace, &id, &mut current, 0..0, &[33]);
    let edits = [edit(2, 4, &[0xd800])];
    let file = workspace.file(&id).unwrap();
    let plan = file.formatting_edits(0, &current, &edits).unwrap().unwrap();
    assert!(plan.is_user_event("format"));
    let (range, _, _) = plan.changes.iter_changes(false).next().unwrap();
    assert_eq!(range, 4..6); // Formatting's pinned mapping applies the prefix edit twice.
    let expected = current.text().clone();
    accept(&mut workspace, &id, &mut current, plan.as_spec());
    assert_eq!(current.text(), &expected);
    assert!(workspace.sync(SyncKind::None).unwrap().is_empty());
    let file = workspace.file(&id).unwrap();
    assert_eq!(file.synced(), &expected);
    assert_eq!(file.version(), 1);
    assert!(!file.has_pending_changes());
    assert!(matches!(
        file.formatting_edits(0, &current, &edits),
        Err(LspError::VersionMismatch {
            requested: 0,
            snapshot: Some(1),
            ..
        })
    ));
    assert!(workspace.sync(SyncKind::Incremental).unwrap().is_empty());
    workspace.close_file(&id).unwrap();
    let (_, event) = workspace
        .open_file(A, "plaintext", expected.clone())
        .unwrap();
    assert_eq!(
        event,
        Utf16DocumentEvent::DidOpen {
            uri: A.into(),
            language_id: "plaintext".into(),
            version: 2,
            text: expected.to_units()
        }
    );
}

fn state(doc: &Text, config: StateConfig) -> EditorState {
    EditorState::new_with_config(TextInput::Text(doc), EditorSelection::single(0, 0), config)
        .unwrap()
}

fn record(
    workspace: &mut Utf16DocumentWorkspace,
    id: &Utf16DocumentId,
    state: &mut EditorState,
    range: Units<usize>,
    units: &[u16],
) {
    accept(
        workspace,
        id,
        state,
        TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range,
                insert: TextInput::Units(units),
            }])),
            ..TransactionSpec::default()
        },
    );
}

fn accept(
    workspace: &mut Utf16DocumentWorkspace,
    id: &Utf16DocumentId,
    state: &mut EditorState,
    spec: TransactionSpec<'_>,
) {
    let prepared = state.prepare_transaction(&[spec]).unwrap();
    let accepted = prepared.plan().changes.clone();
    let next = prepared.apply().unwrap().state;
    workspace
        .record_change(id, state.text(), &accepted)
        .unwrap();
    assert_eq!(workspace.file(id).unwrap().draft(), next.text());
    *state = next;
}

fn edit(start: u32, end: u32, units: &[u16]) -> Utf16TextEdit {
    let position = |character| Position { line: 0, character };
    Utf16TextEdit {
        range: Range {
            start: position(start),
            end: position(end),
        },
        new_text: units.into(),
    }
}

fn pack(units: &[u16]) -> Value {
    let tail = units.iter().rev().take_while(|&&unit| unit == 120).count();
    json!([&units[..units.len() - tail], tail])
}

fn pack_lines(doc: &Text) -> Vec<Value> {
    doc.to_lines().iter().map(|line| pack(line)).collect()
}
