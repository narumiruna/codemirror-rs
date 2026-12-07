use std::{ops::Range as UnitRange, sync::Arc};

use codemirror_lint::lint::{Severity, utf16::batch};
use codemirror_lsp_client::{
    LspError, Position, SyncKind, Utf16DiagnosticPublication, Utf16DocumentId,
    Utf16DocumentWorkspace, Utf16ServerDiagnostic, lsp::Range, server_diagnostics_from_json_utf16,
    server_diagnostics_utf16,
};
use codemirror_state::utf16::{
    Change, ChangePermission, ChangeSet, EditorSelection, EditorState, StateConfig, Text,
    TextInput, TransactionChanges, TransactionSpec,
};
use serde_json::{Value, json};

fn diagnostic_rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/utf16_diagnostics.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn decoded_push_matches_the_pinned_node_lifecycle() {
    replay_diagnostics(server_diagnostics_from_json_utf16);
}

fn replay_diagnostics(
    mut decode: impl FnMut(
        &Utf16DocumentWorkspace,
        &str,
    ) -> Result<Option<Utf16DiagnosticPublication>, LspError>,
) {
    let mut rows = diagnostic_rows();
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(header["package"], "@codemirror/lsp-client@6.3.1");
    assert_eq!(header["integrity"], pin["integrity"]);

    let uri = header["uri"].as_str().unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(header["lines"].clone()).unwrap();
    let initial = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let new_state = || make_state(&initial, StateConfig::new(&[124, 124], false));
    let mut state = new_state();
    let mut workspace = Utf16DocumentWorkspace::default();
    let (mut id, _) = workspace
        .open_file(uri, "plaintext", initial.clone())
        .unwrap();

    for row in rows {
        let name = row["name"].as_str().unwrap();
        if let Some(changes) = row["changes"].as_array() {
            let changes = ChangeSet::of(
                state.text().len(),
                changes.iter().map(|edit| {
                    let at = |key| usize::try_from(edit[key].as_u64().unwrap()).unwrap();
                    Change::new(
                        at("from")..at("to"),
                        state.to_text(&units(&edit["insert"])).unwrap(),
                    )
                }),
            )
            .unwrap();
            edit(&mut workspace, &id, &mut state, &changes, None);
        } else if row["sync"] == true {
            assert_eq!(workspace.sync(SyncKind::Incremental).unwrap().len(), 1);
        } else if row["close"] == true {
            workspace.close_file(&id).unwrap();
        } else if row["reopen"] == true {
            id = workspace
                .open_file(uri, "plaintext", initial.clone())
                .unwrap()
                .0;
            state = new_state();
        } else {
            let push = &row["push"];
            let target = push["uri"].as_str().unwrap();
            let items: Vec<_> = push["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| Utf16ServerDiagnostic {
                    range: (&item["range"]).try_into().unwrap(),
                    severity: item["severity"].as_i64(),
                    message: units(&item["message"]),
                })
                .collect();
            let old_marks = batch::diagnostic_markers(&state).unwrap();
            match decode(&workspace, row["paramsJSON"].as_str().unwrap()) {
                Ok(Some(publication)) => {
                    assert_eq!(publication.uri, target, "{name}");
                    assert_eq!(json!(publication.version), row["version"], "{name}");
                    let result: Vec<_> = publication
                        .diagnostics
                        .iter()
                        .map(|d| packed(&d.unit_range().expect("checked LSP position"), d))
                        .collect();
                    assert_eq!(json!(result), row["published"], "{name}");
                    install(&mut state, publication.diagnostics);
                }
                other => {
                    match other {
                        Ok(None) => assert!(row["published"].is_null(), "{name}"),
                        Err(LspError::InvalidPosition(pos)) => {
                            assert_eq!(row["published"], "invalid", "{name}");
                            assert_eq!(pos, items.last().unwrap().range.start, "{name}");
                        }
                        _ => panic!("{name}: unexpected result {other:?}"),
                    }
                    if !old_marks.is_empty() {
                        assert!(
                            Arc::ptr_eq(&old_marks, &batch::diagnostic_markers(&state).unwrap()),
                            "{name}"
                        );
                    }
                }
            }
        }
        let mut live = Vec::new();
        batch::for_each_diagnostic(&state, |range, d| live.push(packed(&range, &d))).unwrap();
        assert_eq!(json!(live), row["live"], "{name}");
        assert_eq!(json!(state.text().to_lines()), row["draft"], "{name}");
        if let Some(file) = workspace.file(&id) {
            assert_eq!(json!(file.version()), row["version"], "{name}");
            assert_eq!(json!(file.synced().to_lines()), row["synced"], "{name}");
            assert_eq!(file.draft(), state.text(), "{name}");
            assert_eq!(json!(file.has_pending_changes()), row["pending"], "{name}");
        } else {
            assert!(row["version"].is_null(), "{name}");
        }
    }
}

#[cfg(unix)]
#[test]
#[ignore = "requires NODE set to the path of a local Node.js executable"]
fn stdio_diagnostics_replay_pinned_push_in_node() {
    use std::{path::Path, time::Duration};

    use LosslessTransportEvent::{PublishDiagnostics, RawNotification, Transport};
    use TransportEvent::{Initialized, Message, ProtocolError};
    use codemirror_lsp_client::{
        rpc::{RpcError, RpcId, RpcMessage},
        transport::{
            EditTransportEvent, LosslessTransportEvent, Program, StdioTransport, TransportEvent,
        },
    };

    const WAIT: Duration = Duration::from_secs(5);
    const METHOD: &str = "textDocument/publishDiagnostics";
    let notification =
        |params: &str| format!(r#"{{"jsonrpc":"2.0","method":"{METHOD}","params":{params}}}"#);
    let node = std::fs::canonicalize(std::env::var_os("NODE").expect("set NODE")).unwrap();
    let peer = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/utf16_diagnostics_stdio_peer.mjs");
    let mut program = Program::new(node).arg(peer);
    for row in diagnostic_rows() {
        if let Some(params) = row["paramsJSON"].as_str() {
            program = program.arg(notification(params));
        }
    }

    // Keep the batch larger than one transport read. The literal non-ASCII
    // character also distinguishes UTF-8 byte length from JavaScript length.
    let clear = format!(
        r#"{{"uri":"open",{}"extra":"é", "version":null, "diagnostics":[]}}"#,
        " ".repeat(8192)
    );
    let typed = [
        r#"{"uri":"open","version":1,"diagnostics":false}"#,
        r#"{"uri":"file:///unopened","version":"bad","diagnostics":["\ud800"]}"#,
        r#"{"uri":"open","diagnostics":false}"#,
    ];
    for params in typed {
        program = program.arg(notification(params));
    }
    program = program.arg(format!(
        r#"{{"params": {clear} , "\u006dethod":"textDocument\/publishDiagnostics","jsonrpc":"2.0"}}"#
    ));
    let bad = [
        (
            format!(r#"{{"jsonrpc":"1.0","method":"{METHOD}","params":{{"extra":"\ud800"}}}}"#),
            RpcError::InvalidMessage("jsonrpc"),
        ),
        (
            format!(
                r#"{{"jsonrpc":"2.0","method":"{METHOD}","params":{{"extra":"\ud800"}},"error":{{}}}}"#
            ),
            RpcError::InvalidMessage("call has response fields"),
        ),
        (
            format!(r#"{{"jsonrpc":"2.0","method":"{METHOD}","params":{{}},"result":null}}"#),
            RpcError::InvalidMessage("call has response fields"),
        ),
        (
            format!(r#"{{"jsonrpc":"2.0","method":"{METHOD}","params":{{}},"id":null}}"#),
            RpcError::InvalidMessage("id"),
        ),
        (
            format!(r#"{{"jsonrpc":"2.0","method":"{METHOD}"}}"#),
            RpcError::InvalidMessage("params"),
        ),
        (notification("null"), RpcError::InvalidMessage("params")),
        (notification("[]"), RpcError::InvalidMessage("params")),
        (
            notification(r#"{"uri":"unknown","diagnostics":["\u00zz"]}"#),
            RpcError::InvalidJson,
        ),
        (
            format!("{} null", notification("{}")),
            RpcError::InvalidJson,
        ),
        (
            format!(
                r#"{{"jsonrpc":"2.0","method":"{METHOD}","params":{{}},"extra":"\ud800","extra":null}}"#
            ),
            RpcError::InvalidJson,
        ),
    ];
    for (body, _) in &bad {
        program = program.arg(body);
    }
    let raw = diagnostic_rows()
        .find_map(|row| row["paramsJSON"].as_str().map(notification))
        .unwrap();
    program = program
        .arg(r#"{"jsonrpc":"2.0","method":"test/other","params":{"text":"\ud800"}}"#)
        .arg(format!(
            r#"{{"jsonrpc":"2.0","method":"{METHOD}","id":"server","params":{{}}}}"#
        ))
        .arg(r#"{"jsonrpc":"2.0","method":"test/ordinary","params":[]}"#)
        .arg(&raw)
        .arg(&raw)
        .arg(notification("{}"));

    let mut transport = StdioTransport::spawn(&program).unwrap();
    transport.initialize(Default::default(), WAIT).unwrap();
    let mut poll = || {
        transport
            .next_lossless_event(WAIT)
            .unwrap()
            .expect("no peer event")
    };
    assert!(matches!(poll(), Transport(Initialized)));
    let mut receive = |expected: &str| {
        let PublishDiagnostics { params_json } = poll() else {
            panic!("expected push diagnostics: {expected}")
        };
        assert_eq!(&*params_json, expected);
        params_json
    };
    replay_diagnostics(|workspace, params| {
        server_diagnostics_from_json_utf16(workspace, &receive(params))
    });

    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace
        .open_file("open", "plaintext", Text::default())
        .unwrap();
    let [stale, unknown, invalid] =
        typed.map(|params| server_diagnostics_from_json_utf16(&workspace, &receive(params)));
    assert!(stale.unwrap().is_none());
    assert!(unknown.unwrap().is_none());
    assert_eq!(
        invalid.unwrap_err(),
        LspError::InvalidFormat("PublishDiagnosticsParams.diagnostics")
    );
    let clear = server_diagnostics_from_json_utf16(&workspace, &receive(&clear))
        .unwrap()
        .unwrap();
    assert_eq!((clear.uri.as_str(), clear.version), ("open", 0));
    assert!(clear.diagnostics.is_empty());
    let file = workspace.file(&id).unwrap();
    assert_eq!(file.draft(), &Text::default());
    assert!(!file.has_pending_changes());

    for (_, error) in bad {
        let event = poll();
        assert!(
            matches!(&event, Transport(ProtocolError(actual)) if actual == &error),
            "{event:?}"
        );
    }
    assert!(matches!(
        poll(),
        RawNotification { method, params_json }
            if method == "test/other" && &*params_json == r#"{"text":"\ud800"}"#
    ));
    assert!(
        matches!(poll(), Transport(Message(RpcMessage::Request { id: RpcId::String(id), method, .. })) if id == "server" && method == METHOD)
    );
    assert!(
        matches!(poll(), Transport(Message(RpcMessage::Notification { method, params })) if method == "test/ordinary" && params == Some(json!([])))
    );
    assert!(matches!(
        transport.next_event(WAIT).unwrap(),
        Some(ProtocolError(RpcError::InvalidJson))
    ));
    assert!(matches!(
        transport.next_edit_event(WAIT).unwrap(),
        Some(EditTransportEvent::Transport(ProtocolError(
            RpcError::InvalidJson
        )))
    ));
    assert!(
        matches!(transport.next_edit_event(WAIT).unwrap(), Some(EditTransportEvent::Transport(Message(RpcMessage::Notification { method, params }))) if method == METHOD && params == Some(json!({})))
    );
    assert!(transport.shutdown(WAIT).unwrap().success());
}

#[test]
fn diagnostics_wire_checks_the_target_before_the_list() {
    let mut workspace = Utf16DocumentWorkspace::default();
    workspace
        .open_file("open", "plaintext", Text::default())
        .unwrap();
    let decode = |json| server_diagnostics_from_json_utf16(&workspace, json);
    for ignored in [
        r#"{"uri":"unknown","version":"invalid","diagnostics":false}"#,
        r#"{"uri":"open","version":1,"diagnostics":false}"#,
    ] {
        assert!(decode(ignored).unwrap().is_none());
    }
    for (json, invalid) in [
        (r#"{"uri":1}"#, "PublishDiagnosticsParams.uri"),
        (
            r#"{"uri":"open","version":2147483648}"#,
            "PublishDiagnosticsParams.version",
        ),
        (
            r#"{"uri":"open","diagnostics":null}"#,
            "PublishDiagnosticsParams.diagnostics",
        ),
        (
            r#"{"uri":"open","diagnostics":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"message":"\ud800"},{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"message":42}]}"#,
            "Diagnostic.message",
        ),
        (
            r#"{"uri":"unknown","diagnostics":["\u00zz"]}"#,
            "PublishDiagnosticsParams",
        ),
    ] {
        assert_eq!(
            decode(json).unwrap_err(),
            LspError::InvalidFormat(invalid),
            "{json}"
        );
    }
    let clear = decode(r#"{"uri":"open","version":null,"diagnostics":[]}"#)
        .unwrap()
        .unwrap();
    assert_eq!(clear.version, 0);
    assert!(clear.diagnostics.is_empty());
}

#[test]
fn only_accepted_edits_map_diagnostics_and_invalid_ranges_never_publish() {
    let uri = "file:///memory/filtered";
    let original = Text::from_lines(&[&[0xd83d, 0xde00, 13, 10], &[0xdc00]]).unwrap();
    let mut state = make_state(
        &original,
        StateConfig::default().with_change_filter(|_, plan| {
            if plan.is_user_event("blocked") {
                ChangePermission::Reject
            } else {
                ChangePermission::Allow
            }
        }),
    );
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace
        .open_file(uri, "plaintext", original.clone())
        .unwrap();
    let delete = ChangeSet::of(original.len(), [Change::new(0..3, Text::default())]).unwrap();
    edit(&mut workspace, &id, &mut state, &delete, None);
    let blocked = ChangeSet::of(
        state.text().len(),
        [Change::new(
            0..0,
            Text::from_lines(&[&[b'!' as u16]]).unwrap(),
        )],
    )
    .unwrap();
    let draft = state.text().clone();
    edit(&mut workspace, &id, &mut state, &blocked, Some("blocked"));
    assert_eq!(state.text(), &draft);

    let pos = |character| Position { line: 0, character };
    let item = |start, end| Utf16ServerDiagnostic {
        range: Range { start, end },
        severity: None,
        message: vec![0xd800],
    };
    let good = item(pos(3), pos(4));
    let publication =
        server_diagnostics_utf16(&workspace, uri, Some(0), std::slice::from_ref(&good))
            .unwrap()
            .unwrap();
    let marker = Arc::clone(&publication.diagnostics[0]);
    assert_eq!(marker.range, 0..1);
    install(&mut state, publication.diagnostics);
    let marks = batch::diagnostic_markers(&state).unwrap();

    let reversed = item(pos(2), pos(1)); // Both positions map to zero after the deletion.
    let missing_line = Position {
        line: 2,
        character: 0,
    };
    for (bad, error) in [
        (item(pos(0), pos(5)), LspError::InvalidPosition(pos(5))),
        (
            item(pos(u32::MAX), pos(4)),
            LspError::InvalidPosition(pos(u32::MAX)),
        ),
        (
            item(pos(0), missing_line),
            LspError::InvalidPosition(missing_line),
        ),
        (reversed.clone(), LspError::ReversedRange(reversed.range)),
    ] {
        assert_eq!(
            server_diagnostics_utf16(&workspace, uri, None, &[good.clone(), bad]).unwrap_err(),
            error
        );
        assert!(Arc::ptr_eq(
            &marks,
            &batch::diagnostic_markers(&state).unwrap()
        ));
        let file = workspace.file(&id).unwrap();
        assert_eq!(file.synced(), &original);
        assert_eq!(file.draft(), &draft);
        assert!(file.has_pending_changes());
        assert_eq!(file.version(), 0);
    }
    batch::for_each_diagnostic(&state, |range, diagnostic| {
        assert_eq!(range, 0..1);
        assert!(Arc::ptr_eq(&marker, &diagnostic));
    })
    .unwrap();
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn packed(range: &UnitRange<usize>, diagnostic: &batch::Diagnostic) -> Value {
    let severity = match diagnostic.severity {
        Severity::Hint => "hint",
        Severity::Info => "info",
        Severity::Warning => "warning",
        Severity::Error => "error",
    };
    json!([range.start, range.end, severity, diagnostic.message])
}

fn make_state(doc: &Text, config: StateConfig) -> EditorState {
    EditorState::new_with_config(TextInput::Text(doc), EditorSelection::single(0, 0), config)
        .unwrap()
}

fn install(state: &mut EditorState, diagnostics: Vec<Arc<batch::Diagnostic>>) {
    let plan = batch::set_diagnostics(state, diagnostics).unwrap();
    let next = state
        .prepare_transaction(&[plan.as_spec()])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert_eq!(state.text(), next.text());
    assert_eq!(state.selection(), next.selection());
    *state = next;
}

fn edit(
    workspace: &mut Utf16DocumentWorkspace,
    id: &Utf16DocumentId,
    state: &mut EditorState,
    changes: &ChangeSet,
    user_event: Option<&str>,
) {
    let prepared = state
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(changes)),
            user_event,
            ..TransactionSpec::default()
        }])
        .unwrap();
    let accepted = prepared.plan().changes.clone();
    let next = prepared.apply().unwrap().state;
    workspace
        .record_change(id, state.text(), &accepted)
        .unwrap();
    *state = next;
}
