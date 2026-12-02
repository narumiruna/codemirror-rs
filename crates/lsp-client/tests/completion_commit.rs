use codemirror_lsp_client::{
    DocumentWorkspace, LspError,
    features::{
        CompletionCommitPlan, CompletionEditMode, CompletionList, CompletionTrigger, FeatureError,
        completion_request,
    },
};
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lsp_completion_commit.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn offset(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn workspace(header: &Value) -> DocumentWorkspace {
    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file(
            header["uri"].as_str().unwrap(),
            "plaintext",
            Text::new(header["doc"].as_str().unwrap()),
        )
        .unwrap();
    workspace
}

fn decode(workspace: &DocumentWorkspace, header: &Value, row: &Value) -> CompletionList {
    let uri = header["uri"].as_str().unwrap();
    let request = completion_request(
        workspace,
        uri,
        offset(&header["caret"]),
        CompletionTrigger::Invoked,
    )
    .unwrap();
    assert_eq!(*request.params(), row["params"]);
    request.resolve(workspace, &row["result"]).unwrap().unwrap()
}

#[test]
fn replay_pinned_commit_keys_and_current_edits() {
    let mut rows = fixture();
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    for pin in header["pins"].as_array().unwrap() {
        let package = manifest["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == pin[0])
            .unwrap();
        assert_eq!(package["version"], pin[1]);
        assert_eq!(package["integrity"], pin[2]);
    }
    let uri = header["uri"].as_str().unwrap();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let mut workspace = workspace(&header);
        let list = decode(&workspace, &header, &row);
        let before = row["before"].as_array().unwrap();
        if !before.is_empty() {
            let changes = ChangeSet::new(
                before
                    .iter()
                    .map(|edit| {
                        Change::new(
                            offset(&edit["from"])..offset(&edit["to"]),
                            edit["insert"].as_str().unwrap(),
                        )
                    })
                    .collect(),
            )
            .unwrap();
            workspace.record_change(uri, &changes).unwrap();
        }
        let mut draft = workspace.file(uri).unwrap().draft().clone();
        assert_eq!(draft.as_str(), row["beforeKey"], "{name}");
        assert_eq!(row["unconsumed"], true, "{name}");
        // The host skips modified shortcuts before asking the planner.
        let plan = if row["ctrlKey"] == true {
            None
        } else {
            list.plan_commit(&workspace, 0, row["key"].as_str().unwrap())
                .unwrap()
        };
        assert_eq!(plan.is_some(), row["committed"], "{name}");
        match plan {
            Some(CompletionCommitPlan::Text(plan)) => {
                assert_eq!(
                    plan.stale_additional_edits,
                    usize::from(name == "reused-touched-side-edit"),
                    "{name}"
                );
                if !before.is_empty() {
                    assert!(matches!(
                        list.plan(&workspace, 0, CompletionEditMode::Insert),
                        Err(FeatureError::StaleResponse { .. })
                    ));
                }
                plan.changes.apply_to(&mut draft).unwrap();
                // The planner did not insert the key. The host handles it next.
                assert_eq!(draft.as_str(), row["after"], "{name}");
            }
            Some(CompletionCommitPlan::Snippet(plan)) => {
                assert_eq!(name, "snippet");
                assert_eq!(plan.range, 11..13);
                assert_eq!(plan.template, "print(${1:arg})${0}");
                assert_eq!(
                    Some(plan),
                    list.plan_snippet(&workspace, 0, CompletionEditMode::Insert)
                        .unwrap()
                );
            }
            None => assert_eq!(draft.as_str(), row["after"], "{name}"),
        }
    }
}

#[test]
fn commit_rejects_invalid_reuse_or_replaced_attachment() {
    let mut rows = fixture();
    let header = rows.next().unwrap();
    let row = rows.next().unwrap();
    let uri = header["uri"].as_str().unwrap();
    let mut workspace = workspace(&header);
    let list = decode(&workspace, &header, &row);
    let mut incomplete = row.clone();
    incomplete["result"]["isIncomplete"] = json!(true);
    let incomplete = decode(&workspace, &header, &incomplete);

    assert!(matches!(
        list.plan_commit(&workspace, 1, "."),
        Err(FeatureError::Protocol(LspError::InvalidFormat(
            "completion item index"
        )))
    ));
    assert_eq!(list.plan_commit(&workspace, 0, "").unwrap(), None);
    workspace
        .record_change(uri, &ChangeSet::single(Change::new(13..13, "i")).unwrap())
        .unwrap();
    assert!(matches!(
        incomplete.plan_commit(&workspace, 0, "."),
        Err(FeatureError::StaleResponse { .. })
    ));
    workspace
        .record_change(uri, &ChangeSet::single(Change::new(14..14, "!")).unwrap())
        .unwrap();
    assert!(matches!(
        list.plan_commit(&workspace, 0, "."),
        Err(FeatureError::StaleResponse { .. })
    ));
    workspace.close_file(uri).unwrap();
    workspace
        .open_file(uri, "plaintext", Text::new(header["doc"].as_str().unwrap()))
        .unwrap();
    assert!(matches!(
        list.plan_commit(&workspace, 0, "."),
        Err(FeatureError::StaleResponse { .. })
    ));
}

#[test]
fn commit_does_not_apply_outside_the_active_filter_range() {
    let mut rows = fixture();
    let header = rows.next().unwrap();
    let mut row = rows.next().unwrap();
    row["result"]["items"][0]["textEdit"] = json!({
        "range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 4}},
        "newText": "print",
    });
    let workspace = workspace(&header);
    let list = decode(&workspace, &header, &row);
    assert!(list.plan(&workspace, 0, CompletionEditMode::Insert).is_ok());
    assert!(matches!(
        list.plan_commit(&workspace, 0, "."),
        Err(FeatureError::Unsupported(_))
    ));
}
