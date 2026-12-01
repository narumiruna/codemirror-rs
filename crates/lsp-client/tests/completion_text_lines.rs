use std::{num::NonZeroUsize, ops::Range};

use codemirror_lsp_client::{
    DocumentWorkspace, LspClient, LspError, Position,
    features::{CompletionEditMode, CompletionTrigger, FeatureError, completion_request},
    rpc::{LspEvent, LspSession, RpcMessage},
};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

const URI: &str = "file:///memory/completion.txt";

fn edit(view: &mut EditorView<()>, range: Range<usize>, insert: &str) {
    view.update(
        Transaction::new(ChangeSet::single(Change::new(range, insert)).unwrap()),
        (),
        |_| (None, ()),
    )
    .unwrap();
}

fn replay(name: &str) {
    let mut rows = include_str!("fixtures/lsp_completion_text_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(header["package"], "@codemirror/lsp-client@6.3.1");
    assert_eq!(pin["version"], "6.3.1");
    assert_eq!(header["integrity"], pin["integrity"]);
    assert_eq!(header["uri"], URI);

    let row = rows.find(|row| row["name"] == name).unwrap();
    let state = match row["lines"].as_array() {
        Some(lines) => EditorState::from_text(Text::from_lines(
            &lines
                .iter()
                .map(|line| line.as_str().unwrap())
                .collect::<Vec<_>>(),
        )),
        None => EditorState::new(row["doc"].as_str().unwrap()),
    };
    let mut view = EditorView::<()>::new(state);
    let mut client = LspClient::default();
    let mut session = LspSession::new(NonZeroUsize::MIN);
    let (init_id, _) = session.initialize(Default::default()).unwrap();
    client.connecting().unwrap();
    client.attach(&mut view, URI, "plaintext").unwrap();
    assert!(matches!(
        session.receive(RpcMessage::Response {
            id: Some(init_id.into()),
            outcome: Ok(json!({"capabilities": header["capabilities"]})),
        }),
        Ok(LspEvent::Initialized(_))
    ));
    let caps = session.server_capabilities().unwrap();
    client.connected(caps).unwrap();
    let caret: usize = serde_json::from_value(row["caret"].clone()).unwrap();
    if let Some(insert) = row["beforeRequest"].as_str() {
        edit(&mut view, 0..0, insert);
        assert_eq!(
            client
                .with_workspace(|ws| completion_request(ws, URI, caret, CompletionTrigger::Invoked))
                .unwrap_err(),
            FeatureError::UnsyncedDocument(URI.into())
        );
    }
    assert_eq!(json!(client.flush().unwrap()), row["wire"], "{name}");

    let previous = view.state().text().as_str()[..caret]
        .chars()
        .next_back()
        .unwrap();
    let automatic = CompletionTrigger::automatic(previous, caps);
    let trigger = if row["explicit"] == true {
        assert_eq!(automatic, None, "{name}");
        CompletionTrigger::Invoked
    } else {
        automatic.expect("automatic completion should trigger")
    };
    let request = client
        .with_workspace(|ws| completion_request(ws, URI, caret, trigger))
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    let (id, wire) = session
        .request(request.method(), Some(request.params().clone()))
        .unwrap();
    let wire = Value::from(wire);
    assert_eq!(wire["method"], row["method"], "{name}");
    assert_eq!(wire["params"], row["params"], "{name}");

    if let Some(insert) = row["beforeReply"].as_str() {
        edit(&mut view, 0..0, insert);
    }
    let reply = json!({"jsonrpc": "2.0", "id": wire["id"], "result": row["result"]});
    let LspEvent::Resolution(reply) = session.receive(reply.try_into().unwrap()).unwrap() else {
        panic!("{name}: expected a completion reply");
    };
    assert_eq!(reply.id, id);
    let list = client
        .with_workspace(|ws| request.resolve(ws, &reply.outcome.unwrap()))
        .unwrap_or_else(|error| panic!("{name}: {error}"))
        .unwrap();
    assert_eq!(
        json!([list.range.start, list.range.end]),
        row["responseRange"],
        "{name}"
    );
    assert_eq!(list.items().len(), 1, "{name}");
    if let Some(insert) = row["beforeApply"].as_str() {
        edit(&mut view, 0..0, insert);
    }
    for mode in [CompletionEditMode::Insert, CompletionEditMode::Replace] {
        let plan = client
            .with_workspace(|ws| list.plan(ws, 0, mode))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(
            (plan.invalid_additional_edits, plan.stale_additional_edits),
            (0, 0),
            "{name}"
        );
        let mut accepted = view.state().text().clone();
        plan.changes.apply_to(&mut accepted).unwrap();
        assert_eq!(accepted.as_str(), row["accepted"], "{name}");
    }
}

#[test]
fn pinned_automatic_trigger_maps_text_edits_through_pending_edits() {
    replay("automatic-text-edit");
}

#[test]
fn pinned_manual_completion_at_stored_line_end_uses_default_range() {
    replay("manual-default");
}

#[test]
fn pinned_automatic_identifier_uses_a_default_range_including_content_lf() {
    replay("automatic-identifier");
}

#[test]
fn pinned_raw_string_completion_keeps_protocol_lines() {
    replay("raw-string");
}

fn range(start: (u32, u32), end: (u32, u32)) -> Value {
    json!({"start": {"line": start.0, "character": start.1},
        "end": {"line": end.0, "character": end.1}})
}

#[test]
fn raw_attached_and_structured_unattached_completion_keep_protocol_lines() {
    let assert_protocol_geometry = |ws: &DocumentWorkspace| {
        assert_eq!(
            completion_request(ws, URI, 6, CompletionTrigger::Invoked).unwrap_err(),
            FeatureError::Protocol(LspError::InvalidByteOffset(6))
        );
        let request = completion_request(ws, URI, 10, CompletionTrigger::Invoked).unwrap();
        assert_eq!(
            request.params()["position"],
            json!({"line": 2, "character": 1})
        );
        let result = json!({"isIncomplete": false, "itemDefaults": {"editRange": range((2, 0), (2, 1))},
        "items": [{"label": "complete", "additionalTextEdits": [
            {"range": range((0, 1), (0, 3)), "newText": "🙂"}
        ]}]});
        let list = request.resolve(ws, &result).unwrap().unwrap();
        assert_eq!(list.range, 9..10);
        let plan = list.plan(ws, 0, CompletionEditMode::Insert).unwrap();
        let mut accepted = ws.file(URI).unwrap().draft().clone();
        plan.changes.apply_to(&mut accepted).unwrap();
        assert_eq!(accepted.as_str(), "a🙂\r\nb\rcomplete\nd");
    };
    let text = Text::from_lines(&["a😀\r", "b\rc", "d"]);
    let mut unattached = DocumentWorkspace::default();
    unattached
        .open_file(URI, "plaintext", text.clone())
        .unwrap();
    assert_protocol_geometry(&unattached);

    let mut view = EditorView::<()>::new(EditorState::new(text.as_str()));
    let mut client = LspClient::default();
    client.attach(&mut view, URI, "plaintext").unwrap();
    client.with_workspace(assert_protocol_geometry);
}

#[test]
fn attached_completion_keeps_strict_and_stale_range_checks() {
    let text = Text::from_lines(&["a😀\r", "p\n😀word", "tail"]);
    let mut view = EditorView::<()>::new(EditorState::from_text(text));
    let mut client = LspClient::default();
    client.attach(&mut view, URI, "plaintext").unwrap();
    let request = client
        .with_workspace(|ws| completion_request(ws, URI, 17, CompletionTrigger::Invoked))
        .unwrap();
    let text_edit =
        |r| json!([{"label": "replacement", "textEdit": {"range": r, "newText": "replacement"}}]);
    for (r, expected) in [
        (
            range((1, 3), (1, 8)),
            LspError::InvalidPosition(Position {
                line: 1,
                character: 3,
            }),
        ),
        (
            range((1, 4), (1, 9)),
            LspError::InvalidPosition(Position {
                line: 1,
                character: 9,
            }),
        ),
        (
            range((0, 4), (1, 8)),
            LspError::InvalidFormat("completion edit range"),
        ),
        (
            range((1, 4), (1, 7)),
            LspError::InvalidFormat("completion edit range"),
        ),
    ] {
        client.with_workspace(|ws| {
            assert_eq!(
                request.resolve(ws, &text_edit(r)).unwrap_err(),
                FeatureError::Protocol(expected)
            )
        });
    }
    let result = json!([{"label": "replacement", "textEdit": {"range": range((1, 4), (1, 8)), "newText": "replacement"},
    "additionalTextEdits": [
        {"range": range((0, 2), (0, 3)), "newText": "invalid"},
        {"range": range((0, 0), (0, 1)), "newText": "stale"}
    ]}]);
    edit(&mut view, 0..1, "b");
    let list = client.with_workspace(|ws| {
        let list = request.resolve(ws, &result).unwrap().unwrap();
        let plan = list.plan(ws, 0, CompletionEditMode::Insert).unwrap();
        assert_eq!(
            (plan.invalid_additional_edits, plan.stale_additional_edits),
            (1, 1)
        );
        assert_eq!(
            plan.changes.changes().collect::<Vec<_>>(),
            [(&(13..17), "replacement")]
        );
        list
    });
    edit(&mut view, 14..15, "!");
    client.with_workspace(|ws| {
        for error in [
            request.resolve(ws, &result).unwrap_err(),
            list.plan(ws, 0, CompletionEditMode::Insert).unwrap_err(),
        ] {
            assert_eq!(
                error,
                FeatureError::StaleResponse {
                    uri: URI.into(),
                    requested: 0,
                    current: Some(0)
                }
            );
        }
    });
}
