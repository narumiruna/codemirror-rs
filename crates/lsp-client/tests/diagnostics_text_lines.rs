use codemirror_lint::lint::Severity;
use codemirror_lsp_client::{
    DocumentWorkspace, LspClient, LspError, Position, lsp::Range, rpc::RpcMessage,
    server_diagnostics,
};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

const PUBLISH: &str = "textDocument/publishDiagnostics";
const URI: &str = "file:///memory/diagnostics.txt";
const LINES: &[&str] = &["a😀\r\néz", "x\rtail"];

fn replay(case: &str) {
    let mut rows = include_str!("fixtures/lsp_diagnostics_text_lines.jsonl")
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
    assert_eq!(header["integrity"], pin["integrity"]);
    assert_eq!(
        header["package"],
        format!(
            "@codemirror/lsp-client@{}",
            pin["version"].as_str().unwrap()
        )
    );

    let row = rows.find(|row| row["name"] == case).unwrap();
    let open = &row["didOpen"]["params"]["textDocument"];
    let uri = open["uri"].as_str().unwrap();
    let synced = open["text"].as_str().unwrap();
    let state = if let Some(lines) = row["lines"].as_array() {
        let lines: Vec<_> = lines.iter().map(|line| line.as_str().unwrap()).collect();
        EditorState::from_text(Text::from_lines(&lines))
    } else {
        // The upstream string constructor normalizes CRLF. Replay its wire text.
        EditorState::new(synced)
    };
    let mut view = EditorView::<()>::new(state);
    let mut client = LspClient::default();
    client.attach(&mut view, uri, "plaintext").unwrap();
    client.connected(&header["capabilities"]).unwrap();
    assert_eq!(client.flush().unwrap(), [row["didOpen"].clone()]);

    let edits = row["edits"].as_array().unwrap();
    if !edits.is_empty() {
        let changes = edits.iter().map(|edit| {
            let from = usize::try_from(edit["from"].as_u64().unwrap()).unwrap();
            Change::new(from..from, edit["insert"].as_str().unwrap())
        });
        let tx = Transaction::new(ChangeSet::new(changes.collect()).unwrap());
        view.update(tx, (), |_| (None, ())).unwrap();
    }
    let message = RpcMessage::try_from(row["notification"].clone()).unwrap();
    let publication = client.with_workspace(|ws| {
        let file = ws.file(uri).unwrap();
        assert_eq!(file.synced().as_str(), synced);
        assert_eq!(file.draft().as_str(), row["draft"]);
        assert_eq!(file.has_pending_changes(), !edits.is_empty());
        server_diagnostics(ws, &message).unwrap().unwrap()
    });
    assert_eq!(publication.uri, uri);
    assert_eq!(publication.version, open["version"]);
    let actual: Vec<_> = publication.diagnostics.iter().map(|d| {
        let severity = match d.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
            Severity::Hint => "hint",
        };
        json!({"from": d.range.start, "to": d.range.end, "message": d.message, "severity": severity})
    }).collect();
    assert_eq!(json!(actual), row["published"]);
}

#[test]
fn attached_diagnostics_count_content_cr_before_stored_lf() {
    replay("content-cr-at-stored-lf");
}

#[test]
fn attached_diagnostics_count_crlf_inside_one_line() {
    replay("same-line-crlf");
}

#[test]
fn attached_diagnostics_resolve_in_synced_text_then_map_both_ends_left() {
    replay("pending-left-association");
}

#[test]
fn attached_raw_diagnostics_match_the_pinned_string_constructor() {
    replay("raw-string");
}

fn diagnostic(line: u32, from: u32, to: u32) -> Value {
    json!({"range": {"start": {"line": line, "character": from}, "end": {"line": line, "character": to}},
        "message": "test"})
}

fn publish(version: i32, diagnostics: Value) -> RpcMessage {
    RpcMessage::notification(
        PUBLISH,
        Some(json!({"uri": URI, "version": version, "diagnostics": diagnostics})),
    )
    .unwrap()
}

#[test]
fn attached_raw_and_unattached_stored_diagnostics_keep_protocol_endings() {
    let check = |ws: &DocumentWorkspace| {
        let publication = server_diagnostics(ws, &publish(0, json!([diagnostic(3, 0, 4)])))
            .unwrap()
            .unwrap();
        assert_eq!(publication.diagnostics[0].range, 13..17);
        let err = server_diagnostics(ws, &publish(0, json!([diagnostic(0, 5, 6)]))).unwrap_err();
        assert_eq!(
            err,
            LspError::InvalidPosition(Position {
                line: 0,
                character: 5
            })
        );
    };
    // Both controls use the same bytes. The lone CR before "tail" is a
    // protocol line break, not an editor line break.
    let stored = Text::from_lines(LINES);
    let mut view = EditorView::<()>::new(EditorState::new(stored.as_str()));
    let mut client = LspClient::default();
    client.attach(&mut view, URI, "plaintext").unwrap();
    client.with_workspace(check);

    let mut workspace = DocumentWorkspace::default();
    workspace.open_file(URI, "plaintext", stored).unwrap();
    check(&workspace);
}

#[test]
fn attached_stored_diagnostics_still_check_versions_and_validate_the_whole_batch() {
    let mut client = LspClient::default();
    let mut view = EditorView::<()>::new(EditorState::from_text(Text::from_lines(LINES)));
    client.attach(&mut view, URI, "plaintext").unwrap();
    let good = diagnostic(0, 0, 1);
    let reversed = diagnostic(0, 3, 1);
    client.with_workspace(|ws| {
        assert!(
            server_diagnostics(ws, &publish(1, Value::Null))
                .unwrap()
                .is_none()
        );
        for (bad, error) in [
            (
                diagnostic(0, 2, 3),
                LspError::InvalidPosition(Position {
                    line: 0,
                    character: 2,
                }),
            ),
            (
                diagnostic(0, 3, 8),
                LspError::InvalidPosition(Position {
                    line: 0,
                    character: 8,
                }),
            ),
            (
                reversed.clone(),
                LspError::ReversedRange(Range::try_from(&reversed["range"]).unwrap()),
            ),
        ] {
            assert_eq!(
                server_diagnostics(ws, &publish(0, json!([good, bad]))).unwrap_err(),
                error
            );
        }
    });
}
