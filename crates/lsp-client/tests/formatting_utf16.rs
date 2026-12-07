use codemirror_lsp_client::{
    FormattingOptions, LspError, SyncKind, Utf16DocumentWorkspace, Utf16TextEdit,
    features::FeatureError, formatting_edits_utf16, formatting_request_utf16,
};
use codemirror_state::utf16::{
    Change, ChangePermission, ChangeSet, EditorSelection, EditorState, Extension, StateConfig,
    Text, TextInput,
};
use serde_json::{Value, json};

fn units(value: &Value) -> Vec<u16> {
    if let Some(text) = value.as_str() {
        text.encode_utf16().collect()
    } else {
        serde_json::from_value(value.clone()).unwrap()
    }
}

fn changes(state: &EditorState, row: &Value) -> ChangeSet {
    ChangeSet::of(
        state.text().len(),
        row.as_array().into_iter().flatten().map(|edit| {
            let [from, to] = ["from", "to"].map(|key| edit[key].as_u64().unwrap() as usize);
            Change::new(from..to, state.to_text(&units(&edit["insert"])).unwrap())
        }),
    )
    .unwrap()
}

const OPTIONS: FormattingOptions = FormattingOptions {
    tab_size: 2,
    insert_spaces: true,
};

#[test]
fn formats_the_exact_lossless_reply_at_the_pinned_mapped_positions() {
    for line in include_str!("fixtures/lsp_pinned_formatting.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = &row["name"];
        let selection = EditorSelection::single(0, 0);
        let start = if let Some(raw) = row["raw"].as_str() {
            EditorState::new_with_extensions(
                TextInput::Units(&raw.encode_utf16().collect::<Vec<_>>()),
                selection,
                Extension::default(),
            )
        } else {
            let lines: Vec<_> = row["lines"].as_array().unwrap().iter().map(units).collect();
            let text =
                Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
            EditorState::new_with_extensions(
                TextInput::Text(&text),
                selection,
                StateConfig::new(&[124, 124], false).into(),
            )
        }
        .unwrap();
        let mut workspace = Utf16DocumentWorkspace::default();
        let uri = row["params"]["textDocument"]["uri"].as_str().unwrap();
        let (id, _) = workspace
            .open_file(uri, "plaintext", start.text().clone())
            .unwrap();
        let options = if row["indent"] == "\t\t" {
            FormattingOptions {
                tab_size: 8,
                insert_spaces: false,
            }
        } else {
            OPTIONS
        };
        let request = formatting_request_utf16(&workspace, &id, options).unwrap();
        assert_eq!(request.method(), "textDocument/formatting");
        assert_eq!(request.capability(), "documentFormattingProvider");
        assert_eq!(request.params(), &row["params"]);
        assert_eq!(request.version(), 0);
        assert!(request.resolve(&workspace, &start, None).unwrap().is_none());
        let first = changes(&start, &row["updates"]);
        workspace.record_change(&id, start.text(), &first).unwrap();
        if row["sync"] == true {
            assert_eq!(workspace.sync(SyncKind::Incremental).unwrap().len(), 1);
            assert_eq!(workspace.file(&id).unwrap().version(), 1);
        }
        let intermediate = start.update(&first, None).unwrap().state;
        let later = changes(&intermediate, &row["later"]);
        workspace
            .record_change(&id, intermediate.text(), &later)
            .unwrap();
        let since = first.compose(&later).unwrap();
        let current = intermediate.update(&later, None).unwrap().state;
        let expected: Vec<_> = row["edits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|edit| Utf16TextEdit {
                range: (&edit["range"]).try_into().unwrap(),
                new_text: units(&edit["newText"]),
            })
            .collect();
        let edits = Utf16TextEdit::list_from_json(row["replyJSON"].as_str().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(edits, expected, "{name}");
        for plan in [
            formatting_edits_utf16(start.text(), &current, &since, &edits)
                .map_err(FeatureError::from),
            request.resolve(&workspace, &current, Some(&edits)),
        ] {
            check_plan(&row, &current, plan);
        }
        assert_eq!(
            workspace.file(&id).unwrap().draft(),
            current.text(),
            "{name}"
        );
    }
}

fn check_plan(
    row: &Value,
    current: &EditorState,
    plan: Result<Option<codemirror_state::utf16::TransactionPlan>, FeatureError>,
) {
    let name = &row["name"];
    let expected_dispatch = row["formatDispatched"]
        .as_bool()
        .unwrap_or_else(|| !row["formatRows"].as_array().unwrap().is_empty());
    if row["rejected"] == true {
        assert!(
            matches!(
                plan,
                Err(FeatureError::Protocol(LspError::InvalidChangeSet))
            ),
            "{name}: {plan:?}"
        );
        assert_eq!(json!(current.text().to_lines()), row["result"], "{name}");
        return;
    }
    let plan = plan.unwrap();
    assert_eq!(plan.is_some(), expected_dispatch, "{name}");
    let mut result = current.text().clone();
    if let Some(plan) = plan {
        assert!(plan.is_user_event("format"));
        let records: Vec<_> = plan
            .changes
            .iter_changes(true)
            .map(|(range, _, insert)| json!([range.start, range.end, insert.to_lines()]))
            .collect();
        assert_eq!(json!(records), row["formatRows"], "{name}");
        let updated = current
            .prepare_transaction(&[plan.as_spec()])
            .unwrap()
            .apply()
            .unwrap();
        assert_eq!(
            updated.inverse.apply(updated.state.text()).unwrap(),
            *current.text(),
            "{name}"
        );
        result = updated.state.text().clone();
    }
    assert_eq!(json!(result.to_lines()), row["result"], "{name}");
}

#[test]
fn formatting_requests_reject_unsynced_wrong_and_reopened_drafts() {
    let uri = "file:///draft";
    let draft = Text::from_lines(&[&[0xd800], &[0xdc00]]).unwrap();
    let state = EditorState::new(draft.clone(), EditorSelection::single(0, 0)).unwrap();
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace
        .open_file(uri, "plaintext", draft.clone())
        .unwrap();
    assert!(matches!(
        formatting_request_utf16(
            &workspace,
            &id,
            FormattingOptions {
                tab_size: u32::MAX,
                ..OPTIONS
            }
        ),
        Err(FeatureError::Protocol(LspError::InvalidFormat(
            "FormattingOptions.tabSize"
        )))
    ));
    let request = formatting_request_utf16(&workspace, &id, OPTIONS).unwrap();
    let unrelated = EditorState::new(
        Text::from_lines(&[&draft.to_units()]).unwrap(),
        EditorSelection::single(0, 0),
    )
    .unwrap();
    assert_eq!(unrelated.text().to_units(), draft.to_units());
    assert_eq!(
        request
            .resolve(&workspace, &unrelated, Some(&[]))
            .unwrap_err(),
        FeatureError::Protocol(LspError::InvalidChangeSet)
    );
    let edit = ChangeSet::of(
        draft.len(),
        [Change::new(0..0, Text::from_lines(&[&[0xd800]]).unwrap())],
    )
    .unwrap();
    workspace.record_change(&id, &draft, &edit).unwrap();
    assert_eq!(
        formatting_request_utf16(&workspace, &id, OPTIONS).unwrap_err(),
        FeatureError::UnsyncedDocument(uri.into())
    );
    workspace.close_file(&id).unwrap();
    workspace.open_file(uri, "plaintext", draft).unwrap();
    assert_eq!(
        request.resolve(&workspace, &state, Some(&[])).unwrap_err(),
        FeatureError::StaleResponse {
            uri: uri.into(),
            requested: 0,
            current: Some(1)
        }
    );
}

#[test]
fn rejects_reversed_ranges_overlapping_replacements_and_wrong_snapshots() {
    use codemirror_lsp_client::lsp::{Position, Range};
    let doc = Text::from_lines(&[&[0xd800, 0xd83d, 0xdc01, 120], &[0xdc00]]).unwrap();
    let snapshot = EditorState::new(doc.clone(), EditorSelection::single(0, 0)).unwrap();
    let none = ChangeSet::of(doc.len(), []).unwrap();
    let make = |from, to| Utf16TextEdit {
        range: Range {
            start: Position {
                line: 0,
                character: from,
            },
            end: Position {
                line: 0,
                character: to,
            },
        },
        new_text: vec![0xd800],
    };
    for (edits, reason) in [
        (vec![make(2, 1)], LspError::ReversedRange(make(2, 1).range)),
        (vec![make(1, 3), make(2, 4)], LspError::OverlappingEdits),
        (
            vec![make(0, 5)],
            LspError::InvalidPosition(make(0, 5).range.end),
        ),
    ] {
        assert_eq!(
            formatting_edits_utf16(&doc, &snapshot, &none, &edits).unwrap_err(),
            reason
        );
    }
    let unrelated = Text::from_lines(&[&[0xd800, 0xd83d, 0xdc01, 120, 10, 0xdc00]]).unwrap();
    assert_eq!(unrelated.to_units(), doc.to_units());
    assert_eq!(
        formatting_edits_utf16(&unrelated, &snapshot, &none, &[make(1, 3)]).unwrap_err(),
        LspError::InvalidChangeSet
    );
    assert_eq!(snapshot.text(), &doc);

    let protected = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        StateConfig::default()
            .with_change_filter(|_, plan| {
                assert!(plan.is_user_event("format"));
                ChangePermission::Reject
            })
            .into(),
    )
    .unwrap();
    let plan = formatting_edits_utf16(&doc, &protected, &none, &[make(1, 3)])
        .unwrap()
        .unwrap();
    assert!(plan.doc_changed());
    let result = protected
        .prepare_transaction(&[plan.as_spec()])
        .unwrap()
        .apply()
        .unwrap();
    assert_eq!(result.state.text(), &doc);
}
