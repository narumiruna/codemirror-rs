use std::{collections::VecDeque, ops::Range};

use codemirror_lsp_client::lsp::{
    LspError, SyncKind, Utf16DiagnosticsSyncTimer, Utf16DocumentId, Utf16DocumentWorkspace,
};
use codemirror_state::utf16::{
    ChangeSpec, EditorSelection, EditorState, StateConfig, Text, TextInput, TransactionChanges,
    TransactionSpec,
};
use codemirror_view::view::utf16::{EditorView, TransactionStep};
use serde_json::{Value, json};

fn view(doc: &Text) -> EditorView {
    let state = EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        StateConfig::default()
            .with_line_separator(&[124, 124])
            .into(),
    )
    .unwrap();
    EditorView::new(state)
}

fn edit<'a>(changes: &'a [ChangeSpec<'a>]) -> TransactionSpec<'a> {
    TransactionSpec {
        changes: Some(TransactionChanges::Specs(changes)),
        ..Default::default()
    }
}

fn change(range: Range<usize>, units: &[u16]) -> ChangeSpec<'_> {
    ChangeSpec {
        range,
        insert: TextInput::Units(units),
    }
}

#[test]
fn matches_pinned_diagnostics_timers_and_lossless_wire_messages() {
    let mut rows = include_str!("fixtures/utf16_diagnostics_sync.jsonl")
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
    assert_eq!(header["package"], "@codemirror/lsp-client@6.3.1");
    assert_eq!(header["integrity"], pin["integrity"]);
    let docs: [(String, Vec<Vec<u16>>); 2] =
        serde_json::from_value(header["docs"].clone()).unwrap();
    let mut workspace = Utf16DocumentWorkspace::default();
    let mut views: [Option<(Utf16DocumentId, EditorView)>; 2] = [None, None];
    let mut pending: VecDeque<(u64, Utf16DiagnosticsSyncTimer)> = VecDeque::new();
    let mut syncs = 0;
    for row in rows {
        let step = &row["step"];
        let now = row["time"].as_u64().unwrap();
        let mut wire = Vec::new();
        let mut scheduled = Vec::new();
        for i in row["open"].as_array().into_iter().flatten() {
            let index = serde_json::from_value::<usize>(i.clone()).unwrap();
            let (uri, lines) = &docs[index];
            let text =
                Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
            let editor = view(&text);
            let (id, open) = workspace.open_file(uri, "plaintext", text).unwrap();
            assert!(views[index].replace((id, editor)).is_none());
            wire.push(open.to_json());
        }
        if let Some(edit_spec) = row.get("edit") {
            let (i, from, to, text): (usize, usize, usize, Vec<u16>) =
                serde_json::from_value(edit_spec.clone()).unwrap();
            let (id, editor) = views[i].as_mut().unwrap();
            let update = editor
                .dispatch(&[edit(&[change(from..to, &text)])])
                .unwrap();
            if let Some(timer) = workspace
                .record_view_update_with_diagnostics_sync(id, &update)
                .unwrap()
            {
                let delay = u64::try_from(timer.delay().as_millis()).unwrap();
                scheduled.push(delay);
                pending.push_back((now + delay, timer));
            }
        }
        if let Some(i) = row.get("select") {
            let i = serde_json::from_value::<usize>(i.clone()).unwrap();
            let (id, editor) = views[i].as_mut().unwrap();
            let update = editor
                .dispatch(&[TransactionSpec {
                    selection: Some(&EditorSelection::single(1, 1)),
                    ..Default::default()
                }])
                .unwrap();
            assert!(
                workspace
                    .record_view_update_with_diagnostics_sync(id, &update)
                    .unwrap()
                    .is_none()
            );
        }
        if let Some(i) = row.get("close") {
            let i = serde_json::from_value::<usize>(i.clone()).unwrap();
            let (id, _) = views[i].take().unwrap();
            wire.push(workspace.close_file(&id).unwrap().to_json());
        }
        let mut sync = |workspace: &mut Utf16DocumentWorkspace| {
            syncs += 1;
            let events = workspace.sync(SyncKind::Incremental).unwrap();
            wire.extend(events.iter().map(|event| event.to_json()));
        };
        if row["manual"] == true {
            sync(&mut workspace);
        }
        while pending.front().is_some_and(|(due, _)| *due <= now) {
            if pending.pop_front().unwrap().1.fire(&workspace) {
                sync(&mut workspace);
            }
        }
        assert_eq!(json!(scheduled), row["scheduled"], "{step}");
        assert_eq!(json!(syncs), row["syncs"], "{step}");
        assert_eq!(json!(wire), row["wire"], "{step}");
    }
    assert!(pending.is_empty());
}

#[test]
fn rejected_and_net_empty_updates_do_not_cancel_a_live_timer() {
    let text = Text::from_units(&[b'a'.into(), 0xd800]).unwrap();
    let mut editor = view(&text);
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace
        .open_file("file:///same", "plaintext", text.clone())
        .unwrap();
    let first = editor
        .dispatch(&[edit(&[change(0..0, &[b'x'.into()])])])
        .unwrap();
    let timer = workspace
        .record_view_update_with_diagnostics_sync(&id, &first)
        .unwrap()
        .unwrap();
    assert_eq!(
        workspace
            .record_view_update_with_diagnostics_sync(&id, &first)
            .unwrap_err(),
        LspError::InvalidChangeSet
    );

    let insertion = TransactionStep::apply(
        editor
            .state()
            .prepare_transaction(&[edit(&[change(1..1, &[0xdc00])])])
            .unwrap(),
    )
    .unwrap();
    let deletion = TransactionStep::apply(
        insertion
            .transaction()
            .state
            .prepare_transaction(&[edit(&[change(1..2, &[])])])
            .unwrap(),
    )
    .unwrap();
    let unchanged = editor.update([insertion, deletion]).unwrap().unwrap();
    assert!(!unchanged.doc_changed());
    assert!(
        workspace
            .record_view_update_with_diagnostics_sync(&id, &unchanged)
            .unwrap()
            .is_none()
    );
    assert!(timer.fire(&workspace));

    let next = editor.dispatch(&[edit(&[change(0..1, &[])])]).unwrap();
    let timer = workspace
        .record_view_update_with_diagnostics_sync(&id, &next)
        .unwrap()
        .unwrap();
    let mut foreign = Utf16DocumentWorkspace::default();
    foreign.open_file(id.uri(), "plaintext", text).unwrap();
    assert!(!timer.fire(&foreign));
}
