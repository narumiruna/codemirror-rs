use std::{collections::BTreeMap, sync::Arc};

use codemirror_lsp_client::{
    LspError, SyncKind, Utf16DocumentId, Utf16DocumentWorkspace, Utf16TextDocumentEdit,
    Utf16TextEdit, Utf16WorkspaceEdit, features::FeatureError, rename_request_utf16,
};
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, LanguageData, StateConfig, Text,
    TextInput, language_data_provider,
};
use serde_json::{Value, json};

fn text(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn editor(text: &Text, separator: &str, extras: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        // Keep the selection away from the requested caret.
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::new(&separator.encode_utf16().collect::<Vec<_>>(), false).into(),
            extras,
        ]),
    )
    .unwrap()
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn typed_reply(reply: &Value) -> Option<Utf16WorkspaceEdit> {
    fn edits(value: &Value) -> Vec<Utf16TextEdit> {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|edit| Utf16TextEdit {
                range: (&edit["range"]).try_into().unwrap(),
                new_text: units(&edit["newText"]),
            })
            .collect()
    }
    if let Some(changes) = reply["changes"].as_object() {
        Some(Utf16WorkspaceEdit::Changes(
            changes
                .iter()
                .map(|(uri, list)| (uri.clone(), edits(list)))
                .collect(),
        ))
    } else if let Some(batches) = reply["documentChanges"].as_array() {
        Some(Utf16WorkspaceEdit::DocumentChanges(
            batches
                .iter()
                .map(|batch| Utf16TextDocumentEdit {
                    uri: batch["textDocument"]["uri"].as_str().unwrap().into(),
                    version: serde_json::from_value(batch["textDocument"]["version"].clone())
                        .unwrap(),
                    edits: edits(&batch["edits"]),
                })
                .collect(),
        ))
    } else {
        assert!(reply.is_null());
        None
    }
}

fn stale(uri: &str, current: i32) -> FeatureError {
    FeatureError::StaleResponse {
        uri: uri.into(),
        requested: 0,
        current: Some(current),
    }
}

#[test]
fn replays_lossless_pinned_rename_requests_and_replies() {
    const A: &str = "file:///memory/a";
    const B: &str = "file:///memory/b";
    let mut lines = include_str!("fixtures/lsp_utf16_rename.jsonl").lines();
    let pin: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    assert_eq!(pin["package"], "@codemirror/lsp-client@6.3.1");
    for line in lines {
        let row: Value = serde_json::from_str(line).unwrap();
        let case = row["case"].as_str().unwrap();
        let mut workspace = Utf16DocumentWorkspace::default();
        let mut drafts = BTreeMap::new();
        let caret = serde_json::from_value(row["caret"].clone()).unwrap();
        let data = Arc::new(LanguageData::default().with("wordChars", units(&row["wordChars"])));
        let extras = language_data_provider(move |_, pos, side| {
            assert_eq!(side, codemirror_state::Assoc::Before);
            if pos == caret {
                vec![data.clone()]
            } else {
                vec![]
            }
        });
        for doc in row["docs"].as_array().unwrap() {
            let uri = doc["uri"].as_str().unwrap();
            let lines: Vec<Vec<u16>> = serde_json::from_value(doc["lines"].clone()).unwrap();
            let state = editor(
                &text(&lines),
                doc["separator"].as_str().unwrap_or_default(),
                extras.clone(),
            );
            let (id, _) = workspace
                .open_file(uri, "plaintext", state.text().clone())
                .unwrap();
            drafts.insert(uri, (id, state));
        }
        let (id, state) = &drafts[A];
        let new_name = units(&row["name"]);
        let request = rename_request_utf16(&workspace, id, state, caret, &new_name).unwrap();
        if case == "no-word" {
            assert!(row["request"].is_null());
            assert!(request.is_none());
            continue;
        }
        let request = request.unwrap();
        assert_eq!(request.capability(), "renameProvider");
        assert_eq!(request.version(), 0);
        assert_eq!(request.params().new_name, new_name);
        assert_eq!(request.method(), row["request"]["method"]);
        assert_eq!(request.params().to_json(), row["request"]["params"]);

        for update in row["updates"].as_array().unwrap() {
            let (id, state) = drafts.get_mut(update["uri"].as_str().unwrap()).unwrap();
            let [from, to] =
                ["from", "to"].map(|key| serde_json::from_value(update[key].clone()).unwrap());
            let insert = state.to_text(&units(&update["insert"])).unwrap();
            let changes =
                ChangeSet::of(state.text().len(), [Change::new(from..to, insert)]).unwrap();
            let accepted = state.update(&changes, None).unwrap();
            workspace.record_change(id, state.text(), &changes).unwrap();
            *state = accepted.state;
            if update["sync"] == true {
                assert_eq!(workspace.sync(SyncKind::Incremental).unwrap().len(), 1);
            }
        }
        let lookup = |id: &Utf16DocumentId| drafts.get(id.uri()).map(|(_, state)| state);
        let reply = Utf16WorkspaceEdit::from_json(row["responseJSON"].as_str().unwrap()).unwrap();
        assert_eq!(reply, typed_reply(&row["response"]), "{case}");
        let result = request.resolve(&workspace, reply.as_ref(), lookup);
        let pinned_targets: Vec<_> = row["dispatched"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["uri"].as_str().unwrap())
            .collect();
        match case {
            "exact" => {
                let plan = result.unwrap().unwrap();
                plan.validate(&workspace, lookup).unwrap();
                let native: Vec<_> = plan
                    .documents()
                    .iter()
                    .map(|batch| {
                        let changes: Vec<_> = batch
                            .changes()
                            .iter_changes(true)
                            .map(|(range, _, insert)| {
                                json!([range.start, range.end, insert.to_lines()])
                            })
                            .collect();
                        let lines = batch.changes().apply(batch.start()).unwrap().to_lines();
                        json!({"uri": batch.id().uri(), "changes": changes, "lines": lines})
                    })
                    .collect();
                assert_eq!(json!(native), row["dispatched"]);
            }
            "touched-query" => {
                assert_eq!(pinned_targets, [B]);
                assert_eq!(result.unwrap_err(), stale(A, 1));
            }
            "touched-target" => {
                assert_eq!(pinned_targets, [A, B]);
                assert_eq!(result.unwrap_err(), stale(B, 0));
            }
            "unknown-target" => {
                assert_eq!(pinned_targets, [A]);
                assert_eq!(
                    result.unwrap_err(),
                    LspError::MissingDocument("file:///memory/missing".into()).into()
                );
            }
            "document-changes" => {
                assert!(pinned_targets.is_empty());
                let plan = result.unwrap().unwrap();
                plan.validate(&workspace, lookup).unwrap();
                let [batch] = plan.documents() else {
                    panic!("expected one target")
                };
                assert_eq!(batch.id().uri(), B);
                let mut expected = vec![0xd83d, 0xde00];
                expected.extend(drafts[B].1.to_text(&new_name).unwrap().to_units());
                assert_eq!(
                    batch.changes().apply(batch.start()).unwrap().to_units(),
                    expected
                );
            }
            "null" => {
                assert!(pinned_targets.is_empty());
                assert!(result.unwrap().is_none());
            }
            _ => panic!("unknown case {case}"),
        }
        for (id, state) in drafts.values() {
            assert_eq!(workspace.file(id).unwrap().draft(), state.text());
        }
    }
}

#[test]
fn rename_requires_matching_stored_lines_and_a_synchronized_origin() {
    let mut workspace = Utf16DocumentWorkspace::default();
    let stored = Text::from_lines(&[&[b'a' as u16], &[b'b' as u16]]).unwrap();
    let embedded = Text::from_lines(&[&[b'a' as u16, 10, b'b' as u16]]).unwrap();
    assert_eq!(stored.to_units(), embedded.to_units());
    let (id, _) = workspace.open_file("origin", "", stored.clone()).unwrap();
    let state = editor(&stored, "", Extension::group([]));
    let mismatch = editor(&embedded, "", Extension::group([]));
    assert_eq!(
        rename_request_utf16(&workspace, &id, &mismatch, 2, &[]).unwrap_err(),
        LspError::InvalidChangeSet.into()
    );
    assert!(
        rename_request_utf16(&workspace, &id, &state, stored.len() + 1, &[])
            .unwrap()
            .is_none()
    );
    let request = rename_request_utf16(&workspace, &id, &state, 2, &[])
        .unwrap()
        .unwrap();
    let end = stored.len();
    let change = ChangeSet::of(
        end,
        [Change::new(end..end, Text::from_lines(&[&[33]]).unwrap())],
    )
    .unwrap();
    workspace.record_change(&id, &stored, &change).unwrap();
    assert_eq!(
        rename_request_utf16(&workspace, &id, &state, 2, &[]).unwrap_err(),
        FeatureError::UnsyncedDocument("origin".into())
    );
    let empty = Utf16WorkspaceEdit::Changes(BTreeMap::new());
    assert_eq!(
        request
            .resolve(&workspace, Some(&empty), |_| unreachable!())
            .unwrap_err(),
        stale("origin", 0)
    );
    assert!(
        request
            .resolve(&workspace, None, |_| unreachable!())
            .unwrap()
            .is_none()
    );
    workspace.close_file(&id).unwrap();
    workspace.open_file("origin", "", stored).unwrap();
    assert_eq!(
        request
            .resolve(&workspace, Some(&empty), |_| unreachable!())
            .unwrap_err(),
        stale("origin", 1)
    );
    assert_eq!(
        rename_request_utf16(&workspace, &id, &state, 2, &[]).unwrap_err(),
        LspError::MissingDocument("origin".into()).into()
    );
}
