use codemirror_lsp_client::{
    DocumentWorkspace, LspClient, LspError, Position,
    features::FeatureError,
    lsp::Range,
    references::{ReferencePanel, find_references, get_reference_panel, references_request},
};
use codemirror_state::{Change, ChangeSet, EditorSelection, EditorState, Text, Transaction};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

type View = EditorView<()>;

fn dispatch(view: &mut View, transaction: Transaction) {
    view.update(transaction, (), |_| (None, ())).unwrap();
}

fn insert(view: &mut View, at: usize, text: &str) {
    dispatch(
        view,
        Transaction::new(ChangeSet::single(Change::new(at..at, text)).unwrap()),
    );
}

fn stored_text(value: &Value) -> Text {
    let lines: Vec<_> = value
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect();
    Text::from_lines(&lines)
}

fn preview_rows(panel: &ReferencePanel) -> Value {
    let mut rows = Vec::new();
    for entry in panel.entries() {
        let preview = entry.preview.as_ref().unwrap();
        if preview.starts_file_group {
            rows.push(json!({"header": preview.file_name}));
        }
        rows.push(
            json!({"line": preview.line_number, "before": preview.before,
            "matched": preview.matched, "after": preview.after}),
        );
    }
    json!(rows)
}

fn activate_rows(
    client: &LspClient,
    source: &mut View,
    target: &mut View,
    raw: &mut View,
    meta: &Value,
) -> Value {
    let mut jumps = Vec::new();
    for i in 0..get_reference_panel(source.state()).unwrap().entries().len() {
        let panel = get_reference_panel(source.state()).unwrap();
        if let Some(select) = panel.select_row(i) {
            dispatch(source, select);
        }
        let panel = get_reference_panel(source.state()).unwrap();
        assert_eq!(panel.selected_index(), i);
        let (uri, tx) = client.with_workspace(|ws| panel.activate(ws)).unwrap();
        assert_eq!(uri, panel.entries()[i].uri);
        let scroll = tx.scroll_into_view();
        assert!(tx.changes().is_empty());
        let view = if uri == meta["uri"] {
            &mut *source
        } else if uri == meta["targetUri"] {
            &mut *target
        } else {
            assert_eq!(uri, meta["rawUri"]);
            &mut *raw
        };
        dispatch(view, tx);
        let selection = view.state().selection().main();
        jumps.push(json!({"uri": uri, "anchor": selection.anchor(), "head": selection.head(), "scrollIntoView": scroll}));
    }
    json!(jumps)
}

fn replay(case: &str) {
    let mut fixture = include_str!("fixtures/lsp_reference_text_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let meta = fixture.next().unwrap();
    let row = fixture.find(|row| row["name"] == case).unwrap();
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
    let open_text = |index: usize| {
        row["opens"][index]["params"]["textDocument"]["text"]
            .as_str()
            .unwrap()
    };
    let uri = meta["uri"].as_str().unwrap();
    let mut source = View::new(if row["rawSource"] == true {
        // The upstream string constructor has already normalized the line endings.
        EditorState::new(open_text(0))
    } else {
        EditorState::from_text(stored_text(&meta["sourceLines"]))
    });
    let mut target = View::new(EditorState::from_text(stored_text(&meta["targetLines"])));
    let mut raw = View::new(EditorState::new(open_text(2)));
    let head = usize::try_from(row["byteOffset"].as_u64().unwrap()).unwrap();
    source
        .set_selection(EditorSelection::single(0, head))
        .unwrap();
    let mut client = LspClient::default();
    for (view, path) in [
        (&mut source, "uri"),
        (&mut target, "targetUri"),
        (&mut raw, "rawUri"),
    ] {
        client
            .attach(view, meta[path].as_str().unwrap(), "plaintext")
            .unwrap();
    }
    client.connected(&meta["capabilities"]).unwrap();
    assert_eq!(json!(client.flush().unwrap()), row["opens"]);
    let request = client
        .with_workspace(|ws| find_references(source.state(), ws, uri))
        .unwrap();
    assert_eq!(request.method(), row["method"]);
    assert_eq!(*request.params(), row["params"]);
    assert_eq!(request.capability(), "referencesProvider");
    if let Some(edits) = row["beforeEdits"].as_array() {
        for edit in edits {
            let at = usize::try_from(edit["from"].as_u64().unwrap()).unwrap();
            if edit["uri"] == meta["targetUri"] {
                insert(&mut target, at, edit["insert"].as_str().unwrap());
            } else {
                assert_eq!(edit["uri"], meta["rawUri"]);
                let change = Change::from_text(at..at, stored_text(&edit["lines"]));
                dispatch(
                    &mut raw,
                    Transaction::new(ChangeSet::single(change).unwrap()),
                );
            }
        }
    }
    assert_eq!(json!(client.flush().unwrap()), row["beforeChanges"]);
    let result = &row["result"];
    let tx = client.with_workspace(|ws| {
        let locations = request.resolve(ws, result).unwrap().unwrap();
        let locations_and_ranges = locations.iter().zip(result.as_array().unwrap());
        assert_eq!(locations.len(), result.as_array().unwrap().len());
        for (entry, wire) in locations_and_ranges {
            assert_eq!(entry.uri, wire["uri"]);
            assert_eq!(entry.range, Range::try_from(&wire["range"]).unwrap());
        }
        let ranges: Vec<_> = locations
            .iter()
            .map(|entry| {
                entry
                    .preview
                    .as_ref()
                    .map(|preview| [preview.byte_range.start, preview.byte_range.end])
            })
            .collect();
        assert_eq!(json!(ranges), row["mapped"]);
        request
            .resolve_panel(source.state(), ws, result)
            .unwrap()
            .unwrap()
    });
    dispatch(&mut source, tx);
    let panel = get_reference_panel(source.state()).unwrap();
    assert_eq!(panel.selected_index(), 0);
    assert_eq!(preview_rows(&panel), row["display"]);
    assert_eq!(
        activate_rows(&client, &mut source, &mut target, &mut raw, &meta),
        row["first"]
    );

    if let Some(text) = row["after"]["insert"].as_str() {
        let at = usize::try_from(row["after"]["from"].as_u64().unwrap()).unwrap();
        insert(&mut target, at, text);
        let latest = get_reference_panel(source.state()).unwrap();
        assert_eq!(latest.entries(), panel.entries());
        assert_eq!(preview_rows(&latest), row["displayAfter"]);
        assert_eq!(
            activate_rows(&client, &mut source, &mut target, &mut raw, &meta),
            row["latest"]
        );
    }
}

#[test]
fn references_replay_stored_source_and_raw_target() {
    replay("stored-source");
}

#[test]
fn references_replay_mixed_targets_and_remap_after_panel_opens() {
    replay("mixed-targets");
}

const SOURCE: &str = "file:///memory/source.txt";
const TARGET: &str = "file:///memory/target.txt";

fn location(line: u32, from: u32, to: u32) -> Value {
    json!({"uri": TARGET, "range": {"start": {"line": line, "character": from},
        "end": {"line": line, "character": to}}})
}

#[test]
fn references_keep_protocol_geometry_for_attached_raw_and_unattached_stored_text() {
    let text = Text::from_lines(&["x\ry", "é😀\r\nitem ->"]);
    let check = |ws: &DocumentWorkspace| {
        let request = references_request(ws, SOURCE, 12).unwrap();
        assert_eq!(
            request.params()["position"],
            json!({"line": 3, "character": 0})
        );
        assert_eq!(
            references_request(ws, SOURCE, 11).unwrap_err(),
            FeatureError::Protocol(LspError::InvalidByteOffset(11))
        );
        let result = json!([location(3, 0, 4)]);
        let state = EditorState::from_text(ws.file(SOURCE).unwrap().draft().clone());
        let mut source = View::new(state);
        let tx = request
            .resolve_panel(source.state(), ws, &result)
            .unwrap()
            .unwrap();
        dispatch(&mut source, tx);
        let panel = get_reference_panel(source.state()).unwrap();
        let preview = panel.entries()[0].preview.as_ref().unwrap();
        assert_eq!(preview.byte_range, 12..16);
        assert_eq!(
            preview_rows(&panel),
            json!([{"header":"target.txt"},
            {"line": 4, "before": "", "matched": "item", "after": " ->"}])
        );
        let (uri, tx) = panel.activate(ws).unwrap();
        assert_eq!(uri, TARGET);
        assert_eq!(tx.selection(), Some(&EditorSelection::single(12, 12)));
    };

    let mut ws = DocumentWorkspace::default();
    ws.open_file(SOURCE, "plaintext", text.clone()).unwrap();
    ws.open_file(TARGET, "plaintext", text.clone()).unwrap();
    check(&ws);
    let mut client = LspClient::default();
    let mut source = View::new(EditorState::new(text.as_str()));
    let mut target = View::new(EditorState::new(text.as_str()));
    client.attach(&mut source, SOURCE, "plaintext").unwrap();
    client.attach(&mut target, TARGET, "plaintext").unwrap();
    client.with_workspace(check);
}

#[test]
fn references_still_validate_stored_ranges_and_reject_reopened_targets() {
    let mut client = LspClient::default();
    let mut source = View::new(EditorState::from_text(Text::from_lines(&["s\rword"])));
    let target_state = EditorState::from_text(Text::from_lines(&["x\ry", "é😀\r\nitem"]));
    let mut target = View::new(target_state.clone());
    client.attach(&mut source, SOURCE, "plaintext").unwrap();
    client.attach(&mut target, TARGET, "plaintext").unwrap();
    let request = client.with_workspace(|ws| references_request(ws, SOURCE, 2).unwrap());
    let valid = location(1, 5, 9);
    let result = json!([valid]);
    let tx = client.with_workspace(|ws| {
        let reversed = location(1, 9, 5);
        let reversed_error = LspError::ReversedRange(Range::try_from(&reversed["range"]).unwrap());
        let invalid = |character| LspError::InvalidPosition(Position { line: 1, character });
        for (bad, reason) in [
            (location(1, 2, 9), invalid(2)),
            (location(1, 5, 10), invalid(10)),
            (reversed, reversed_error),
        ] {
            let error = request
                .resolve_panel(source.state(), ws, &json!([valid, bad]))
                .unwrap_err();
            assert_eq!(error, FeatureError::Protocol(reason));
        }
        request
            .resolve_panel(source.state(), ws, &result)
            .unwrap()
            .unwrap()
    });
    dispatch(&mut source, tx);
    let panel = get_reference_panel(source.state()).unwrap();
    drop(target);
    client.with_workspace(|ws| {
        assert!(request.resolve_panel(source.state(), ws, &result).unwrap().is_none());
        assert!(matches!(panel.activate(ws), Err(FeatureError::StaleResponse { uri, current: None, .. }) if uri == TARGET));
    });
    let mut target = View::new(target_state);
    client.attach(&mut target, TARGET, "plaintext").unwrap();
    client.with_workspace(|ws| {
        let stale = FeatureError::StaleResponse {
            uri: TARGET.into(),
            requested: 0,
            current: Some(1),
        };
        assert_eq!(
            request
                .resolve_panel(source.state(), ws, &result)
                .unwrap_err(),
            stale
        );
        assert_eq!(panel.activate(ws).unwrap_err(), stale);
    });
}
