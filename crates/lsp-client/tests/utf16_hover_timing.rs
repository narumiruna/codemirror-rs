use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use codemirror_lsp_client::{
    SyncKind, Utf16DocumentEvent, Utf16DocumentWorkspace,
    features::{Utf16HoverExchange, Utf16ServerHover, hover_exchange_utf16, hover_tooltips_utf16},
};
use codemirror_state::utf16::{
    ChangeSpec, EditorSelection, EditorState, Text, TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::{
    EditorView,
    tooltips::{HoverPointer, HoverSession, HoverSide, HoverTarget},
};
use serde_json::{Value, json};

#[test]
fn pinned_hover_sync_and_deferred_view_publication() {
    let mut trace = include_str!("fixtures/utf16_hover_timing.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap());
    let config = trace.next().unwrap();
    assert_eq!(
        config["archives"][0]["package"],
        "@codemirror/lsp-client@6.3.1"
    );
    let source = hover_tooltips_utf16(Duration::from_millis(config["hoverTime"].as_u64().unwrap()));
    let lines: Vec<Vec<u16>> = serde_json::from_value(config["lines"].clone()).unwrap();
    let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        source.extension(),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let mut workspace = Utf16DocumentWorkspace::default();
    let uri = config["uri"].as_str().unwrap();
    let (id, open) = workspace.open_file(uri, "plaintext", doc).unwrap();
    let open = pack_event(open);
    let mut hover = HoverSession::default();
    let mut pending: HashMap<u64, Utf16HoverExchange> = HashMap::new();
    let mut next_id = 2;
    let mut hit = None;
    let origin = Instant::now();
    for row in trace {
        let ms = row["at"].as_u64().unwrap();
        let action = row["action"].as_str().unwrap();
        let context = format!("{ms} {action}");
        let now = origin + Duration::from_millis(ms);
        let mut wire = Vec::new();
        if let Some(pos) = row["hit"].as_u64() {
            hit = Some(HoverTarget {
                pos: pos as usize,
                side: HoverSide::After,
            });
        }
        while hover
            .next_deadline()
            .is_some_and(|deadline| deadline <= now)
        {
            let Some(call) = hover.poll(view.state(), now, hit) else {
                break;
            };
            assert_eq!(json!([call.target.pos]), row["hitReads"], "{context}");
            wire.extend(
                workspace
                    .sync(SyncKind::Incremental)
                    .unwrap()
                    .into_iter()
                    .map(pack_event),
            );
            let exchange =
                hover_exchange_utf16(&workspace, &id, view.state(), &mut hover, &source, call)
                    .unwrap()
                    .expect(&context);
            let request = exchange.request();
            wire.push(json!({"method":request.method(),"id":next_id,"params":request.params()}));
            assert!(pending.insert(next_id, exchange).is_none());
            next_id += 1;
        }
        match action {
            "open" => wire.push(open.clone()),
            "advance" | "hit" => {}
            "move" => {
                let pos = hit.unwrap().pos;
                hover.pointer_move(
                    view.state(),
                    now,
                    HoverPointer {
                        position: Some(pos),
                        range_position: Some(pos),
                        over_tooltip: None,
                    },
                    |_| panic!("unexpected close: {context}"),
                );
            }
            "edit" | "selection" => {
                let units: Option<Vec<u16>> =
                    serde_json::from_value(row["insertUnits"].clone()).unwrap();
                let edit = units.as_ref().map(|units| {
                    [ChangeSpec {
                        range: row["from"].as_u64().unwrap() as usize
                            ..row["to"].as_u64().unwrap() as usize,
                        insert: TextInput::Units(units),
                    }]
                });
                let selection = row["anchor"]
                    .as_u64()
                    .map(|pos| EditorSelection::single(pos as usize, pos as usize));
                let update = view
                    .dispatch(&[TransactionSpec {
                        changes: edit.as_ref().map(|edits| TransactionChanges::Specs(edits)),
                        selection: selection.as_ref(),
                        ..TransactionSpec::default()
                    }])
                    .unwrap();
                assert_eq!(
                    json!({"docChanged":update.doc_changed(),"selectionSet":update.selection_set()}),
                    row["effective"],
                    "{context}"
                );
                workspace.record_view_update(&id, &update).unwrap();
                hover.view_updated(update.state(), now);
            }
            "reply" => {
                let exchange = pending
                    .remove(&row["id"].as_u64().unwrap())
                    .expect(&context);
                let raw = row["replyJSON"].as_str().unwrap();
                let publication = exchange
                    .resolve_from_json(&workspace, view.state(), &mut hover, raw)
                    .unwrap();
                assert_eq!(
                    publication.is_some(),
                    row["published"].is_array(),
                    "{context}"
                );
                if let Some(publication) = publication {
                    let contents = Utf16ServerHover::from_json(raw).unwrap().unwrap().contents;
                    assert_eq!(publication.hover.contents, contents, "{context}");
                    let snapshot = view.state().clone();
                    let prepared = publication.prepare(&snapshot).unwrap().expect(&context);
                    let update = view.dispatch_prepared(prepared).unwrap();
                    workspace.record_view_update(&id, &update).unwrap();
                    hover.view_updated(update.state(), now);
                    assert_eq!(
                        source.active(view.state()).unwrap().tooltips(),
                        &[publication.tooltip],
                        "{context}"
                    );
                }
            }
            _ => panic!("unknown action: {action}"),
        }
        let file = workspace.file(&id).unwrap();
        assert_eq!(json!(file.version()), row["version"], "{context}");
        assert_eq!(json!(file.has_pending_changes()), row["dirty"], "{context}");
        assert_eq!(json!(wire), row["wire"], "{context}");
        let deadlines = hover
            .next_deadline()
            .into_iter()
            .map(|at| (at - origin).as_millis())
            .collect::<Vec<_>>();
        assert_eq!(json!(deadlines), row["due"], "{context}");
        let active = source.active(view.state()).unwrap();
        let anchors = active
            .tooltips()
            .iter()
            .map(|tip| json!([tip.pos, tip.end, tip.above]))
            .collect::<Vec<_>>();
        assert_eq!(json!(anchors), row["active"], "{context}");
    }
    assert!(pending.is_empty());
    assert_eq!(next_id, 6);
}

fn pack_event(event: Utf16DocumentEvent) -> Value {
    match event {
        Utf16DocumentEvent::DidOpen {
            uri,
            language_id,
            version,
            text,
        } => json!({
            "method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":language_id,"version":version,"units":text}},
        }),
        Utf16DocumentEvent::DidChange {
            uri,
            version,
            content_changes,
        } => {
            let [change] = content_changes.as_slice() else {
                panic!("expected a single full sync")
            };
            assert!(change.range.is_none());
            json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":version},"contentChanges":[{"units":change.text}]}})
        }
        _ => panic!("unexpected event"),
    }
}
