use codemirror_rs::{
    Change, ChangeSet, Text,
    lsp::{
        DocumentWorkspace, LspError, SyncKind,
        features::{CompletionEditMode, CompletionTrigger, FeatureError, completion_request},
    },
};
use serde_json::{Value, json};

const REPLAY: &str = include_str!("fixtures/lsp_completion_reuse.jsonl");

#[test]
fn retained_completion_applies_the_current_range_and_untouched_side_edits() {
    let mut rows = REPLAY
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
    assert_eq!(
        meta["package"],
        format!(
            "@codemirror/lsp-client@{}",
            pin["version"].as_str().unwrap()
        )
    );
    assert_eq!(meta["integrity"], pin["integrity"]);
    let uri = meta["uri"].as_str().unwrap();
    let byte = |offset: &Value| usize::try_from(offset.as_u64().unwrap()).unwrap();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let mut workspace = DocumentWorkspace::default();
        workspace
            .open_file(uri, "plaintext", Text::new(meta["doc"].as_str().unwrap()))
            .unwrap();
        let request = completion_request(
            &workspace,
            uri,
            byte(&meta["caret"]),
            CompletionTrigger::Invoked,
        )
        .unwrap();
        assert_eq!(request.params(), &row["params"], "{name}");
        let list = request
            .resolve(&workspace, &row["response"])
            .unwrap()
            .unwrap();
        for edit in row["changes"].as_array().unwrap() {
            let range = byte(&edit["from"])..byte(&edit["to"]);
            let changes =
                ChangeSet::single(Change::new(range, edit["insert"].as_str().unwrap())).unwrap();
            workspace.record_change(uri, &changes).unwrap();
        }
        if name == "map-untouched-side-edit" {
            workspace.sync(SyncKind::Full).unwrap();
        }
        assert!(matches!(
            list.plan(&workspace, 0, CompletionEditMode::Insert),
            Err(FeatureError::StaleResponse { .. })
        ));
        let plan = list.plan_reused_insert(&workspace, 0);
        if let Some(expected) = row["accepted"].as_str() {
            let plan = plan.unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(plan.invalid_additional_edits, 0, "{name}");
            assert_eq!(
                plan.stale_additional_edits,
                usize::from(name == "skip-touched-side-edit"),
                "{name}"
            );
            workspace.record_change(uri, &plan.changes).unwrap();
            assert_eq!(
                workspace.file(uri).unwrap().draft().as_str(),
                expected,
                "{name}"
            );
        } else {
            assert!(
                matches!(plan, Err(FeatureError::StaleResponse { .. })),
                "{name}"
            );
        }
    }
}

#[test]
fn reuse_keeps_workspace_and_edit_safety_checks() {
    let uri = "file:///test.txt";
    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file(uri, "plaintext", Text::new(".word"))
        .unwrap();
    let request = completion_request(&workspace, uri, 3, CompletionTrigger::Invoked).unwrap();
    let range = |start, end| {
        json!({
            "start": {"line": 0, "character": start}, "end": {"line": 0, "character": end}
        })
    };
    let result = json!([
        {"label": "first"},
        {"label": "other range", "textEdit": {"range": range(2, 5), "newText": "other"}},
        {"label": "overlap", "additionalTextEdits": [{"range": range(2, 5), "newText": "collision"}]},
        {"label": "snippet", "insertTextFormat": 2, "insertText": "${1:arg}$0"}
    ]);
    let list = request.resolve(&workspace, &result).unwrap().unwrap();
    assert!(matches!(
        list.plan_reused_insert(&workspace, 1),
        Err(FeatureError::StaleResponse { .. })
    ));
    assert_eq!(
        list.plan_reused_insert(&workspace, 2),
        Err(LspError::OverlappingEdits.into())
    );
    assert_eq!(
        list.plan_reused_insert(&workspace, 3),
        Err(FeatureError::Unsupported("completion snippet expansion"))
    );

    // This edit takes the original left boundary with it even though the new
    // filter text would be valid. Reopening the URI cannot revive the list.
    let changes = ChangeSet::single(Change::new(0..2, "a")).unwrap();
    workspace.record_change(uri, &changes).unwrap();
    assert!(matches!(
        list.plan_reused_insert(&workspace, 0),
        Err(FeatureError::StaleResponse { .. })
    ));
    workspace.close_file(uri).unwrap();
    workspace
        .open_file(uri, "plaintext", Text::new(".word"))
        .unwrap();
    assert!(matches!(
        list.plan_reused_insert(&workspace, 0),
        Err(FeatureError::StaleResponse { .. })
    ));
}
