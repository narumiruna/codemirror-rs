use std::collections::BTreeMap;

use codemirror_lsp_client::{
    LspError, Position, SyncKind, Utf16DocumentId, Utf16DocumentWorkspace, Utf16TextDocumentEdit,
    Utf16TextEdit, Utf16WorkspaceEdit, Utf16WorkspaceEditRequest, features::FeatureError,
    lsp::Range,
};
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, StateConfig, Text, TextInput,
};
use serde_json::{Value, json};

#[derive(Default)]
struct Drafts {
    workspace: Utf16DocumentWorkspace,
    editors: BTreeMap<String, (Utf16DocumentId, EditorState)>,
}

impl Drafts {
    fn open(&mut self, uri: &str, state: EditorState) {
        let (id, _) = self
            .workspace
            .open_file(uri, "", state.text().clone())
            .unwrap();
        self.editors.insert(uri.into(), (id, state));
    }

    fn plain(&mut self, uri: &str, text: &str) {
        self.open(uri, editor(&[text.encode_utf16().collect()], ""));
    }

    fn id(&self, uri: &str) -> &Utf16DocumentId {
        &self.editors[uri].0
    }

    fn editor(&self, id: &Utf16DocumentId) -> Option<&EditorState> {
        self.editors.get(id.uri()).map(|(_, state)| state)
    }

    fn close(&mut self, uri: &str) {
        let (id, _) = self.editors.remove(uri).unwrap();
        self.workspace.close_file(&id).unwrap();
    }

    fn update(&mut self, uri: &str, from: usize, to: usize, insert: &[u16]) {
        let (id, state) = self.editors.get_mut(uri).unwrap();
        let change = Change::new(from..to, state.to_text(insert).unwrap());
        let changes = ChangeSet::of(state.text().len(), [change]).unwrap();
        let accepted = state.update(&changes, None).unwrap();
        self.workspace
            .record_change(id, state.text(), &changes)
            .unwrap();
        *state = accepted.state;
    }
}

fn editor(lines: &[Vec<u16>], separator: &str) -> EditorState {
    let lines: Vec<_> = lines.iter().map(Vec::as_slice).collect();
    let text = Text::from_lines(&lines).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        StateConfig::new(&separator.encode_utf16().collect::<Vec<_>>(), false).into(),
    )
    .unwrap()
}

fn typed_edits(value: &Value) -> Vec<Utf16TextEdit> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|item| Utf16TextEdit {
            range: (&item["range"]).try_into().unwrap(),
            new_text: serde_json::from_value(item["newText"].clone()).unwrap(),
        })
        .collect()
}

fn pos(line: u32, character: u32) -> Position {
    Position { line, character }
}

fn edit(from: u32, to: u32) -> Utf16TextEdit {
    Utf16TextEdit {
        range: Range {
            start: pos(0, from),
            end: pos(0, to),
        },
        new_text: vec![0xdc00],
    }
}

fn changes(uri: &str, edits: Vec<Utf16TextEdit>) -> Utf16WorkspaceEdit {
    Utf16WorkspaceEdit::Changes(BTreeMap::from([(uri.into(), edits)]))
}

fn document(uri: &str, version: Option<i32>, edits: Vec<Utf16TextEdit>) -> Utf16TextDocumentEdit {
    Utf16TextDocumentEdit {
        uri: uri.into(),
        version,
        edits,
    }
}

fn stale(uri: &str, requested: i32, current: Option<i32>) -> FeatureError {
    FeatureError::StaleResponse {
        uri: uri.into(),
        requested,
        current,
    }
}

#[test]
fn replays_pinned_rename_and_checks_deliberate_differences() {
    let mut lines = include_str!("fixtures/lsp_utf16_workspace_edit.jsonl").lines();
    let pin: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    assert_eq!(pin["package"], "@codemirror/lsp-client@6.3.1");
    for line in lines {
        let row: Value = serde_json::from_str(line).unwrap();
        let mut drafts = Drafts::default();
        let docs = row["docs"].as_array().unwrap();
        for doc in docs {
            let text = serde_json::from_value::<Vec<Vec<u16>>>(doc["lines"].clone()).unwrap();
            drafts.open(
                doc["uri"].as_str().unwrap(),
                editor(&text, doc["separator"].as_str().unwrap_or_default()),
            );
        }
        let [a, b] = [0, 1].map(|i| docs[i]["uri"].as_str().unwrap());
        let request = Utf16WorkspaceEditRequest::capture(&drafts.workspace, drafts.id(a)).unwrap();
        for update in row["updates"].as_array().unwrap() {
            let insert = serde_json::from_value::<Vec<u16>>(update["insert"].clone()).unwrap();
            let [from, to] = ["from", "to"].map(|key| update[key].as_u64().unwrap() as usize);
            drafts.update(update["uri"].as_str().unwrap(), from, to, &insert);
            if update["sync"] == true {
                assert_eq!(
                    drafts.workspace.sync(SyncKind::Incremental).unwrap().len(),
                    1
                );
            }
        }
        let result = &row["result"];
        let edit = if let Some(items) = result["documentChanges"].as_array() {
            Utf16WorkspaceEdit::DocumentChanges(
                items
                    .iter()
                    .map(|item| {
                        let id = &item["textDocument"];
                        document(
                            id["uri"].as_str().unwrap(),
                            serde_json::from_value(id["version"].clone()).unwrap(),
                            typed_edits(&item["edits"]),
                        )
                    })
                    .collect(),
            )
        } else {
            Utf16WorkspaceEdit::Changes(
                result["changes"]
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(uri, batch)| (uri.clone(), typed_edits(batch)))
                    .collect(),
            )
        };
        let plan = request.resolve(&drafts.workspace, &edit, |id| drafts.editor(id));
        match row["name"].as_str().unwrap() {
            "exact-units-and-composed-mapping" => {
                let plan = plan.unwrap();
                plan.validate(&drafts.workspace, |id| drafts.editor(id))
                    .unwrap();
                let records: Vec<_> = plan.documents().iter().map(|batch| {
                    let state = drafts.editor(batch.id()).unwrap();
                    let tx = state.update(batch.changes(), None).unwrap();
                    let changes: Vec<_> = batch.changes().iter_changes(true)
                        .map(|(range, _, insert)| json!([range.start, range.end, insert.to_lines()])).collect();
                    assert_eq!(tx.inverse.apply(tx.state.text()).unwrap(), *batch.start());
                    json!({"uri": batch.id().uri(), "changes": changes, "lines": tx.state.text().to_lines()})
                }).collect();
                assert_eq!(json!(records), row["applied"]);
                assert!(row["rejected"].is_null());
            }
            "document-changes-only" => {
                assert_eq!(row["applied"], json!([]));
                let plan = plan.unwrap();
                let batches = plan.documents();
                assert_eq!(
                    batches
                        .iter()
                        .map(|batch| batch.id().uri())
                        .collect::<Vec<_>>(),
                    [b, a]
                );
                for (batch, unit) in batches.iter().zip([0xd800, 0xdc00]) {
                    assert_eq!(
                        batch.changes().apply(batch.start()).unwrap().to_units(),
                        [unit]
                    );
                }
            }
            "skips-unopened-and-empty" => {
                assert_eq!(row["applied"][0]["uri"], a);
                assert_eq!(
                    plan.unwrap_err(),
                    LspError::MissingDocument("file:///memory/missing".into()).into()
                );
            }
            "touched-endpoint" => {
                assert_eq!(row["applied"][1]["uri"], b);
                assert_eq!(plan.unwrap_err(), stale(b, 0, Some(0)));
            }
            "invalid-later-target" => {
                assert_eq!(row["applied"][0]["uri"], a);
                assert_eq!(row["rejected"], "RangeError");
                assert_eq!(
                    plan.unwrap_err(),
                    LspError::InvalidPosition(pos(1, 0)).into()
                );
            }
            "column-past-stored-line" => {
                assert_eq!(row["applied"][0]["uri"], b);
                assert_eq!(
                    plan.unwrap_err(),
                    LspError::InvalidPosition(pos(0, 4)).into()
                );
            }
            name => panic!("unexpected fixture {name}"),
        }
        for (id, editor) in drafts.editors.values() {
            assert_eq!(drafts.workspace.file(id).unwrap().draft(), editor.text());
        }
        let pending = matches!(
            row["name"].as_str(),
            Some("exact-units-and-composed-mapping" | "touched-endpoint")
        );
        assert_eq!(
            drafts.workspace.sync(SyncKind::Incremental).unwrap().len(),
            usize::from(pending)
        );
    }
}

#[test]
fn checks_versions_and_request_lifetimes() {
    let mut drafts = Drafts::default();
    drafts.plain("a", "alpha");
    drafts.plain("b", "bravo");
    let request = Utf16WorkspaceEditRequest::capture(&drafts.workspace, drafts.id("a")).unwrap();
    drafts.plain("late", "late");
    let resolve = |drafts: &Drafts, edit: &Utf16WorkspaceEdit| {
        request.resolve(&drafts.workspace, edit, |id| drafts.editor(id))
    };
    let versioned = |version| {
        Utf16WorkspaceEdit::DocumentChanges(vec![document("b", Some(version), vec![edit(2, 4)])])
    };
    drafts.update("b", 0, 0, &[33]);
    assert_eq!(
        resolve(&drafts, &versioned(0)).unwrap_err(),
        stale("b", 0, Some(0))
    );
    assert_eq!(
        versioned(0)
            .plan(&drafts.workspace, |id| drafts.editor(id))
            .unwrap_err(),
        stale("b", 0, Some(0))
    );
    let direct = changes("b", vec![edit(2, 4)])
        .plan(&drafts.workspace, |id| drafts.editor(id))
        .unwrap();
    assert_eq!(
        direct.documents()[0]
            .changes()
            .iter_changes(true)
            .next()
            .unwrap()
            .0,
        3..5
    );
    drafts.workspace.sync(SyncKind::Incremental).unwrap();
    assert_eq!(
        direct
            .validate(&drafts.workspace, |id| drafts.editor(id))
            .unwrap_err(),
        stale("b", 0, Some(1))
    );
    let null_version =
        Utf16WorkspaceEdit::DocumentChanges(vec![document("b", None, vec![edit(2, 4)])]);
    let mapped = resolve(&drafts, &null_version).unwrap();
    assert_eq!(
        mapped.documents()[0].changes(),
        direct.documents()[0].changes()
    );
    for (wire, snapshot) in [(0, 1), (1, 0)] {
        assert_eq!(
            resolve(&drafts, &versioned(wire)).unwrap_err(),
            LspError::VersionMismatch {
                uri: "b".into(),
                requested: wire,
                snapshot: Some(snapshot),
            }
            .into()
        );
    }
    assert!(
        versioned(1)
            .plan(&drafts.workspace, |id| drafts.editor(id))
            .is_ok()
    );
    assert_eq!(
        resolve(&drafts, &changes("late", vec![])).unwrap_err(),
        LspError::MissingDocument("late".into()).into()
    );
    drafts.close("b");
    assert_eq!(
        resolve(&drafts, &changes("b", vec![])).unwrap_err(),
        stale("b", 0, None)
    );
    drafts.plain("b", "bravo");
    assert_eq!(
        resolve(&drafts, &changes("b", vec![edit(0, 1)])).unwrap_err(),
        stale("b", 0, Some(2))
    );
    let empty = Utf16WorkspaceEdit::DocumentChanges(vec![]);
    let plan = resolve(&drafts, &empty).unwrap();
    let mut other = Drafts::default();
    other.plain("a", "alpha");
    other.plain("b", "bravo");
    assert_eq!(resolve(&other, &empty).unwrap_err(), stale("a", 0, Some(0)));
    drafts.update("a", 0, 0, &[33]);
    assert_eq!(
        Utf16WorkspaceEditRequest::capture(&drafts.workspace, drafts.id("a")).unwrap_err(),
        FeatureError::UnsyncedDocument("a".into())
    );
    drafts.close("a");
    drafts.plain("a", "alpha");
    assert_eq!(
        resolve(&drafts, &empty).unwrap_err(),
        stale("a", 0, Some(1))
    );
    assert_eq!(
        plan.validate(&drafts.workspace, |_| unreachable!())
            .unwrap_err(),
        stale("a", 0, Some(1))
    );
}

#[test]
fn checks_all_ranges_and_rejects_duplicate_batches_even_if_empty() {
    let mut drafts = Drafts::default();
    drafts.plain("x", "text");
    let plan = |edit: Utf16WorkspaceEdit| edit.plan(&drafts.workspace, |id| drafts.editor(id));
    let reversed = edit(3, 2);
    for (edits, reason) in [
        (vec![edit(1, 3), edit(2, 4)], LspError::OverlappingEdits),
        (vec![edit(1, 3), edit(1, 1)], LspError::OverlappingEdits),
        (
            vec![reversed.clone()],
            LspError::ReversedRange(reversed.range),
        ),
        (vec![edit(0, 5)], LspError::InvalidPosition(pos(0, 5))),
        (
            vec![edit(u32::MAX, u32::MAX)],
            LspError::InvalidPosition(pos(0, u32::MAX)),
        ),
    ] {
        assert_eq!(plan(changes("x", edits)).unwrap_err(), reason.into());
    }
    let batch = document("x", None, vec![]);
    assert_eq!(
        plan(Utf16WorkspaceEdit::DocumentChanges(vec![
            batch.clone(),
            batch
        ]))
        .unwrap_err(),
        LspError::RepeatedDocument("x".into()).into()
    );
    let empty = plan(changes("x", vec![])).unwrap();
    assert!(empty.documents()[0].changes().is_empty());
    assert_eq!(
        changes("missing", vec![])
            .plan(&drafts.workspace, |_| unreachable!())
            .unwrap_err(),
        LspError::MissingDocument("missing".into()).into()
    );
}

#[test]
fn requires_the_exact_draft_and_revalidates_the_whole_plan() {
    let mut drafts = Drafts::default();
    drafts.plain("a", "alpha");
    drafts.open("b", editor(&[vec![0xd800, 10, 0xdc00]], "||"));
    let wrong_lines = editor(&[vec![0xd800], vec![0xdc00]], "||");
    let wrong_separator = editor(&[vec![0xd800, 10, 0xdc00]], "\n");
    assert_eq!(
        wrong_lines.text().to_units(),
        drafts.editors["b"].1.text().to_units()
    );
    let edit = Utf16WorkspaceEdit::DocumentChanges(vec![
        document("a", None, vec![edit(2, 3)]),
        document("b", None, vec![edit(1, 2)]),
    ]);
    let using = |id: &Utf16DocumentId, state| {
        if id.uri() == "b" {
            Some(state)
        } else {
            drafts.editor(id)
        }
    };
    assert_eq!(
        edit.plan(&drafts.workspace, |id| using(id, &wrong_lines))
            .unwrap_err(),
        LspError::InvalidChangeSet.into()
    );
    let plan = edit
        .plan(&drafts.workspace, |id| drafts.editor(id))
        .unwrap();
    assert_eq!(
        plan.validate(&drafts.workspace, |id| using(id, &wrong_separator))
            .unwrap_err(),
        LspError::InvalidChangeSet.into()
    );
    assert_eq!(
        plan.validate(&drafts.workspace, |_| None).unwrap_err(),
        LspError::MissingDocument("a".into()).into()
    );
    drafts.update("b", 0, 0, &[33]);
    drafts.update("b", 0, 1, &[]);
    assert_eq!(plan.documents()[1].start(), drafts.editors["b"].1.text());
    assert!(
        !drafts
            .workspace
            .file(drafts.id("b"))
            .unwrap()
            .has_pending_changes()
    );
    assert_eq!(
        plan.validate(&drafts.workspace, |id| drafts.editor(id))
            .unwrap_err(),
        stale("b", 0, Some(0))
    );
    drafts.close("b");
    drafts.open("b", editor(&[vec![0xd800, 10, 0xdc00]], "||"));
    assert_eq!(
        plan.validate(&drafts.workspace, |id| drafts.editor(id))
            .unwrap_err(),
        stale("b", 0, Some(1))
    );
}
