use codemirror_lsp_client::{
    LspError, Position, SyncKind, Utf16DocumentEvent, Utf16DocumentId, Utf16DocumentWorkspace,
    features::FeatureError,
    lsp::Range,
    references::{
        Utf16ReferencePanelKeyAction, Utf16ReferencesRequest, Utf16ServerReference,
        close_reference_panel_utf16, get_reference_panel_utf16, references_request_utf16,
    },
};
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, Text, TransactionPlan,
};
use codemirror_view::view::utf16::{EditorView, panels::panel_groups};
use serde_json::{Value, json};

fn offset(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn stored_text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = lines
        .as_array()
        .unwrap()
        .iter()
        .map(|line| serde_json::from_value(line.clone()).unwrap())
        .collect();
    let slices: Vec<_> = lines.iter().map(Vec::as_slice).collect();
    Text::from_lines(&slices).unwrap()
}

fn apply(workspace: &mut Utf16DocumentWorkspace, ids: &[Utf16DocumentId], edits: &Value) {
    for edit in edits.as_array().unwrap() {
        let id = ids.iter().find(|id| edit["uri"] == id.uri()).unwrap();
        let draft = workspace.file(id).unwrap().draft().clone();
        let changes = ChangeSet::of(
            draft.len(),
            [Change::new(
                offset(&edit["from"])..offset(&edit["to"]),
                stored_text(&edit["lines"]),
            )],
        )
        .unwrap();
        workspace.record_change(id, &draft, &changes).unwrap();
    }
}

fn sync(workspace: &mut Utf16DocumentWorkspace) -> Value {
    json!(
        workspace
            .sync(SyncKind::Incremental)
            .unwrap()
            .iter()
            .map(|event| {
                assert!(matches!(event, Utf16DocumentEvent::DidChange { .. }));
                "textDocument/didChange"
            })
            .collect::<Vec<_>>()
    )
}

#[test]
fn replays_pinned_find_references_wire_mappings_and_panel_rows() {
    let mut rows = include_str!("fixtures/utf16_references.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let meta = rows.next().unwrap();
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

    for row in rows {
        let mut workspace = Utf16DocumentWorkspace::default();
        let ids: Vec<_> = row["opens"]
            .as_array()
            .unwrap()
            .iter()
            .map(|open| {
                workspace
                    .open_file(
                        open["uri"].as_str().unwrap(),
                        "plaintext",
                        stored_text(&open["lines"]),
                    )
                    .unwrap()
                    .0
            })
            .collect();
        apply(&mut workspace, &ids, &row["prepare"]);
        assert_eq!(sync(&mut workspace), row["before"]);
        let head = offset(&row["head"]);
        let request = references_request_utf16(&workspace, &ids[0], head)
            .unwrap()
            .unwrap();
        assert_eq!(request.method(), row["method"]);
        assert_eq!(*request.params(), row["params"]);
        assert_eq!(meta["capabilities"][request.capability()], true);
        assert_eq!(request.source_offset(), head);
        assert_eq!(
            request.version(),
            workspace.file(&ids[0]).unwrap().version()
        );
        for (batch, events) in row["syncs"]
            .as_array()
            .unwrap()
            .iter()
            .zip(row["synced"].as_array().unwrap())
        {
            apply(&mut workspace, &ids, batch);
            assert_eq!(sync(&mut workspace), *events);
        }
        apply(&mut workspace, &ids, &row["pending"]);
        for uri in row["close"].as_array().into_iter().flatten() {
            let id = ids.iter().find(|id| *uri == id.uri()).unwrap();
            workspace.close_file(id).unwrap();
        }
        let items: Option<Vec<_>> = row["result"].as_array().map(|items| {
            items
                .iter()
                .map(|item| Utf16ServerReference {
                    uri: item["uri"].as_str().unwrap().into(),
                    range: Range::try_from(&item["range"]).unwrap(),
                })
                .collect()
        });
        let result = request.resolve(&workspace, items.as_deref()).unwrap();
        replay_panel(&row, &mut workspace, &ids, request, items.as_deref());
        assert_eq!(result.is_none(), items.is_none());
        let Some(result) = result else { continue };
        let mut rows = Vec::new();
        let items = items.unwrap();
        assert_eq!(result.len(), items.len());
        for (i, (got, original)) in result.iter().zip(items).enumerate() {
            assert_eq!(got.uri, original.uri);
            assert_eq!(got.range, original.range);
            let Some(p) = &got.preview else {
                assert!(row["mapped"][i].is_null());
                continue;
            };
            assert_eq!(
                json!([p.source_range.start, p.source_range.end]),
                row["original"][i]
            );
            assert_eq!(
                json!([p.draft_range.start, p.draft_range.end]),
                row["mapped"][i]
            );
            if p.starts_file_group {
                rows.push(json!({"header": p.file_name}));
            }
            rows.push(json!({"line": p.line_number, "before": p.before, "matched": p.matched, "after": p.after}));
        }
        let panel_rows = (!rows.is_empty()).then_some(rows);
        assert_eq!(json!(panel_rows), row["display"], "{}", row["name"]);
    }
}

fn draft_state(workspace: &Utf16DocumentWorkspace, id: &Utf16DocumentId) -> EditorState {
    EditorState::new(
        workspace.file(id).unwrap().draft().clone(),
        EditorSelection::single(0, 0),
    )
    .unwrap()
}

fn dispatch(view: &mut EditorView, plan: TransactionPlan) {
    assert!(plan.changes.is_empty());
    let start = view.state().clone();
    view.dispatch_prepared(plan.prepare(&start)).unwrap();
}

fn replay_panel(
    row: &Value,
    workspace: &mut Utf16DocumentWorkspace,
    ids: &[Utf16DocumentId],
    request: Utf16ReferencesRequest,
    items: Option<&[Utf16ServerReference]>,
) {
    let mut view = EditorView::new(draft_state(workspace, &ids[0]));
    let opening = request
        .resolve_panel(view.state(), workspace, items)
        .unwrap();
    assert_eq!(opening.is_none(), row["display"].is_null());
    let Some(opening) = opening else { return };
    dispatch(&mut view, opening);
    let opened = get_reference_panel_utf16(&view).unwrap();
    assert_eq!(panel_groups(&view).bottom, [opened.id()]);
    assert_eq!(opened.selected_index(), 0);
    let entries = opened.entries().to_vec();
    apply(workspace, ids, &row["afterPanel"]);
    for step in row["interactions"].as_array().unwrap() {
        let panel = get_reference_panel_utf16(&view).unwrap();
        let selected = panel.selected_index();
        let action = if let Some(key) = step["key"].as_str() {
            panel.key_action(view.state(), key)
        } else {
            if let Some(plan) = panel.select_row(view.state(), offset(&step["click"])) {
                dispatch(&mut view, plan);
            }
            Some(Utf16ReferencePanelKeyAction::Activate)
        };
        assert_eq!(json!(action.is_some()), step["handled"]);
        let mut jumps = Vec::new();
        match action {
            None | Some(Utf16ReferencePanelKeyAction::Keep) => (),
            Some(Utf16ReferencePanelKeyAction::Update(plan)) => dispatch(&mut view, plan),
            Some(Utf16ReferencePanelKeyAction::Activate) => {
                let panel = get_reference_panel_utf16(&view).unwrap();
                let entry = &entries[panel.selected_index()];
                let id = ids.iter().find(|id| id.uri() == entry.uri).unwrap();
                let target = draft_state(workspace, id);
                let (got_id, plan) = panel.activate(workspace, &target).unwrap();
                assert_eq!(got_id.uri(), id.uri());
                assert!(plan.changes.is_empty());
                let selection = plan.selection.as_ref().unwrap().main();
                jumps.push(json!({"uri": got_id.uri(), "selection": [selection.anchor(), selection.head()], "scroll": plan.scroll_into_view}));
            }
        }
        assert_eq!(json!(jumps), step["jumps"]);
        let panel = get_reference_panel_utf16(&view);
        assert_eq!(json!(panel.is_some()), step["open"]);
        assert_eq!(
            json!(panel.map_or(selected, |panel| panel.selected_index())),
            step["row"]
        );
        if let Some(panel) = panel {
            assert_eq!(panel.entries(), entries);
        } else {
            assert!(panel_groups(&view).bottom.is_empty());
        }
    }
}

const SOURCE: &str = "file:///session/project/main";
const TARGET: &str = "file:///session/project/lib/target";
const UNKNOWN: &str = "https://example.invalid/no-fetch";

fn open(workspace: &mut Utf16DocumentWorkspace, uri: &str) -> Utf16DocumentId {
    workspace
        .open_file(
            uri,
            "",
            Text::from_lines(&[&[65, 0xd83d, 0xde00, 66]]).unwrap(),
        )
        .unwrap()
        .0
}

fn location(uri: &str, start: u32, end: u32) -> Utf16ServerReference {
    Utf16ServerReference {
        uri: uri.into(),
        range: Range {
            start: Position {
                line: 0,
                character: start,
            },
            end: Position {
                line: 0,
                character: end,
            },
        },
    }
}

fn request(workspace: &Utf16DocumentWorkspace, source: &Utf16DocumentId) -> Utf16ReferencesRequest {
    references_request_utf16(workspace, source, 2)
        .unwrap()
        .unwrap()
}

fn insert(workspace: &mut Utf16DocumentWorkspace, id: &Utf16DocumentId, at: usize, unit: u16) {
    let start = workspace.file(id).unwrap().draft().clone();
    let change = ChangeSet::of(
        start.len(),
        [Change::new(at..at, Text::from_lines(&[&[unit]]).unwrap())],
    )
    .unwrap();
    workspace.record_change(id, &start, &change).unwrap();
}

#[test]
fn replacement_and_closed_files_do_not_use_stale_panel_actions() {
    let mut workspace = Utf16DocumentWorkspace::default();
    let source = open(&mut workspace, SOURCE);
    let target = open(&mut workspace, TARGET);
    let mut view = EditorView::new(draft_state(&workspace, &source));
    let entries = [location(TARGET, 1, 2), location(SOURCE, 2, 3)];
    let show = |view: &EditorView, entries: &[Utf16ServerReference]| {
        request(&workspace, &source)
            .resolve_panel(view.state(), &workspace, Some(entries))
            .unwrap()
    };
    let plan = show(&view, &entries).unwrap();
    dispatch(&mut view, plan);
    let first = get_reference_panel_utf16(&view).unwrap().clone();
    let stale_pick = first.select_row(view.state(), 1).unwrap();
    let stale_close = close_reference_panel_utf16(view.state()).unwrap();
    assert!(show(&view, &[location(UNKNOWN, 0, 0)]).is_none());
    assert_eq!(panel_groups(&view).bottom, [first.id()]);
    let replacement = show(&view, &entries).unwrap();
    dispatch(&mut view, replacement);
    let second_id = get_reference_panel_utf16(&view).unwrap().id();
    assert_ne!(second_id, first.id());
    dispatch(&mut view, stale_pick);
    dispatch(&mut view, stale_close);
    let current = get_reference_panel_utf16(&view).unwrap();
    assert_eq!(current.id(), second_id);
    assert_eq!(current.selected_index(), 0);
    assert!(first.key_action(view.state(), "Enter").is_none());
    let target_state = draft_state(&workspace, &target);
    workspace.close_file(&target).unwrap();
    assert!(matches!(
        current.activate(&workspace, &target_state),
        Err(FeatureError::StaleResponse { current: None, .. })
    ));
    let reopened = open(&mut workspace, TARGET);
    assert!(matches!(
        current.activate(&workspace, &draft_state(&workspace, &reopened)),
        Err(FeatureError::StaleResponse {
            current: Some(1),
            ..
        })
    ));
    let close = close_reference_panel_utf16(view.state()).unwrap();
    dispatch(&mut view, close);
    assert!(close_reference_panel_utf16(view.state()).is_none());
}

#[test]
fn guards_source_workspace_and_open_lifetime_even_for_null_and_empty_replies() {
    let mut workspace = Utf16DocumentWorkspace::default();
    let source = open(&mut workspace, SOURCE);
    let mut foreign = Utf16DocumentWorkspace::default();
    let foreign_id = open(&mut foreign, SOURCE);
    assert_eq!(
        references_request_utf16(&workspace, &foreign_id, 2).unwrap_err(),
        LspError::MissingDocument(SOURCE.into()).into()
    );
    let req = request(&workspace, &source);
    let check = |ws: &Utf16DocumentWorkspace, current| {
        let stale = FeatureError::StaleResponse {
            uri: SOURCE.into(),
            requested: 0,
            current,
        };
        let positive = [location(SOURCE, 1, 2)];
        for result in [None, Some(&[][..]), Some(&positive[..])] {
            assert_eq!(req.resolve(ws, result), Err(stale.clone()));
        }
    };
    check(&foreign, Some(0));
    workspace.close_file(&source).unwrap();
    check(&workspace, None);
    open(&mut workspace, SOURCE);
    check(&workspace, Some(1));
}

#[test]
fn rejects_reopened_targets_and_does_not_resolve_uris_opened_after_the_request() {
    let mut workspace = Utf16DocumentWorkspace::default();
    let source = open(&mut workspace, SOURCE);
    let target = open(&mut workspace, TARGET);
    let req = request(&workspace, &source);
    workspace.close_file(&target).unwrap();
    open(&mut workspace, UNKNOWN);
    let items = [
        location(TARGET, 1, 2),
        location(UNKNOWN, 0, 1),
        location(SOURCE, 2, 3),
    ];
    let resolved = req.resolve(&workspace, Some(&items)).unwrap().unwrap();
    assert!(resolved[0].preview.is_none() && resolved[1].preview.is_none());
    let preview = resolved[2].preview.as_ref().unwrap();
    assert_eq!(preview.file_name, "main");
    assert!(preview.starts_file_group);
    assert_eq!(preview.matched, [0xde00]);

    let reopened = open(&mut workspace, TARGET);
    insert(&mut workspace, &reopened, 4, 0xd800);
    sync(&mut workspace);
    assert_eq!(
        req.resolve(&workspace, Some(&items)),
        Err(FeatureError::StaleResponse {
            uri: TARGET.into(),
            requested: 0,
            current: Some(2),
        })
    );
}

#[test]
fn checks_request_bounds_and_validates_typed_server_ranges() {
    let mut workspace = Utf16DocumentWorkspace::default();
    let source = open(&mut workspace, SOURCE);
    let req = request(&workspace, &source);
    assert!(
        references_request_utf16(&workspace, &source, 5)
            .unwrap()
            .is_none()
    );
    assert!(
        references_request_utf16(&workspace, &source, 4)
            .unwrap()
            .is_some()
    );
    insert(&mut workspace, &source, 4, 0xdfff);
    assert_eq!(
        references_request_utf16(&workspace, &source, 2).unwrap_err(),
        FeatureError::UnsyncedDocument(SOURCE.into())
    );
    let past_eof = location(SOURCE, 3, 5); // Position exists in the draft only.
    let mut absent_line = location(SOURCE, 0, 0);
    absent_line.range.end.line = 1;
    for bad in [past_eof, absent_line, location(UNKNOWN, 0, u32::MAX)] {
        let error = LspError::InvalidPosition(bad.range.end);
        assert_eq!(
            req.resolve(&workspace, Some(&[location(SOURCE, 0, 1), bad])),
            Err(error.into())
        );
    }
    for uri in [SOURCE, UNKNOWN] {
        let reversed = location(uri, 3, 2);
        let error = LspError::ReversedRange(reversed.range);
        assert_eq!(
            req.resolve(&workspace, Some(&[reversed])),
            Err(error.into())
        );
    }
}

#[test]
fn independent_mappings_survive_disabled_sync_and_do_not_double_apply_pending_edits() {
    let mut workspace = Utf16DocumentWorkspace::default();
    let source = open(&mut workspace, SOURCE);
    let target = open(&mut workspace, TARGET);
    insert(&mut workspace, &target, 0, 88);
    let older = request(&workspace, &source);
    let resolve =
        |request: &Utf16ReferencesRequest, workspace: &Utf16DocumentWorkspace, from, to| {
            request
                .resolve(workspace, Some(&[location(TARGET, from, to)]))
                .unwrap()
                .unwrap()
                .pop()
                .unwrap()
                .preview
                .unwrap()
        };
    assert_eq!(resolve(&older, &workspace, 1, 2).draft_range, 2..3);
    assert!(workspace.sync(SyncKind::None).unwrap().is_empty());
    assert_eq!(workspace.file(&target).unwrap().version(), 1);
    let later = request(&workspace, &source);
    insert(&mut workspace, &target, 2, 0xd800);
    let old = resolve(&older, &workspace, 1, 2);
    let new = resolve(&later, &workspace, 2, 3);
    assert_eq!(old.source_range, 1..2);
    assert_eq!(new.source_range, 2..3);
    assert_eq!(old.draft_range, 3..4);
    assert_eq!(old.draft_range, new.draft_range);
    assert_eq!(old.matched, [0xd83d]);
    assert_eq!(old.matched, new.matched);
}
