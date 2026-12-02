use std::collections::HashMap;

use codemirror_lsp_client::{DocumentWorkspace, LspClient, LspError, Position};
use codemirror_state::{Assoc, Change, ChangeSet, EditorState, MapMode, Text, Transaction};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

const URI: &str = "file:///memory/mapping.txt";
const TRACE: &str = include_str!("fixtures/lsp_workspace_mapping_lines.jsonl");

#[test]
fn attached_mapping_matches_the_pinned_snapshot_trace() {
    let mut rows = TRACE
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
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
    assert_eq!(header["uri"], URI);
    let lines: Vec<_> = header["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect();
    let mut view = EditorView::new(EditorState::from_text(Text::from_lines(&lines)));
    let mut client = LspClient::default();
    client.attach(&mut view, URI, "plaintext").unwrap();
    client.connected(&json!({"textDocumentSync": 1})).unwrap();
    client.flush().unwrap();

    let mut mappings = HashMap::<String, _>::new();
    for name in [
        "stored-lines",
        "capture-with-pending-insert",
        "sync-and-capture-current-snapshot",
        "replace-across-mapped-positions",
    ] {
        let row = rows.next().unwrap();
        assert_eq!(row["name"], name);
        if let Some(edit) = row.get("edit") {
            let byte = |key| usize::try_from(edit[key].as_u64().unwrap()).unwrap();
            let change = Change::new(byte("from")..byte("to"), edit["insert"].as_str().unwrap());
            let transaction = Transaction::new(ChangeSet::single(change).unwrap());
            view.update(transaction, (), |_| (None, ())).unwrap();
        }
        if row["sync"] == true {
            assert_eq!(client.flush().unwrap().len(), 1);
        }
        if let Some(capture) = row["capture"].as_str() {
            let mapping = client.with_workspace(DocumentWorkspace::workspace_mapping);
            assert!(mappings.insert(capture.into(), mapping).is_none());
        }
        for probe in row["probes"].as_array().unwrap() {
            let mapping = &mappings[probe["mapping"].as_str().unwrap()];
            let position = Position::try_from(&probe["position"]).unwrap();
            let assoc = match probe["assoc"].as_i64().unwrap() {
                -1 => Assoc::Before,
                1 => Assoc::After,
                other => panic!("unexpected association {other}"),
            };
            let mode = match probe["mode"].as_str().unwrap() {
                "Simple" => MapMode::Simple,
                "TrackDel" => MapMode::TrackDel,
                other => panic!("unexpected mapping mode {other}"),
            };
            let byte = probe["byte"]
                .as_u64()
                .map(|byte| usize::try_from(byte).unwrap());
            let mapped = mapping.map_position(URI, position, assoc, mode);
            assert_eq!(mapped, Ok(byte), "{name}: {probe}");
            let utf16 = mapped
                .unwrap()
                .map(|byte| view.state().text().as_str()[..byte].encode_utf16().count());
            assert_eq!(json!(utf16), probe["utf16"], "{name}: {probe}");
        }
    }
    assert!(rows.next().is_none());
}

#[test]
fn mapping_keeps_protocol_lines_for_raw_and_unattached_text() {
    let doc = Text::from_lines(&["a😀\r", "é\rQ", ""]);
    let mut workspace = DocumentWorkspace::default();
    workspace.open_file(URI, "plaintext", doc.clone()).unwrap();
    let unattached = workspace.workspace_mapping();

    let mut client = LspClient::default();
    let mut raw = EditorView::<()>::new(EditorState::new(doc.as_str()));
    client.attach(&mut raw, URI, "plaintext").unwrap();
    let mut stored = EditorView::<()>::new(EditorState::from_text(doc.clone()));
    const STORED_URI: &str = "file:///memory/stored.txt";
    client.attach(&mut stored, STORED_URI, "plaintext").unwrap();
    let attached = client.with_workspace(DocumentWorkspace::workspace_mapping);
    let pos = Position {
        line: 2,
        character: 0,
    };
    for mapping in [&unattached, &attached] {
        assert_eq!(
            mapping.map_position(URI, pos, Assoc::Before, MapMode::Simple),
            Ok(doc.as_str().find('Q'))
        );
    }
    assert_eq!(
        attached.map_position(STORED_URI, pos, Assoc::Before, MapMode::Simple),
        Ok(Some(doc.len()))
    );
    // Native offsets cannot split a scalar or go past a stored line's end.
    for position in [
        Position {
            line: 0,
            character: 2,
        },
        Position {
            line: 0,
            character: 5,
        },
    ] {
        assert_eq!(
            attached.map_position(STORED_URI, position, Assoc::Before, MapMode::Simple),
            Err(LspError::InvalidPosition(position))
        );
    }
}
