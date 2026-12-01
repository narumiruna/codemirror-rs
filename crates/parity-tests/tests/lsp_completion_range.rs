use std::ops::Range;

use codemirror_rs::{
    Change, ChangeSet, Text,
    lsp::{
        DocumentWorkspace, SyncKind,
        features::{CompletionEditMode, CompletionTrigger, FeatureError, completion_request},
    },
};
use serde_json::{Value, json};

fn open(uri: &str, doc: &str) -> DocumentWorkspace {
    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file(uri, "plaintext", Text::new(doc))
        .unwrap();
    workspace
}

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

#[test]
fn default_completion_range_matches_the_pinned_source() {
    let mut records = include_str!("fixtures/lsp_completion_range.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let meta = records.next().unwrap();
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
    for case in records {
        let name = case["name"].as_str().unwrap();
        let workspace = open(uri, case["doc"].as_str().unwrap());
        let request = completion_request(
            &workspace,
            uri,
            byte(&case["caret"]),
            CompletionTrigger::Invoked,
        )
        .unwrap();
        assert_eq!(request.params(), &case["params"], "{name}");
        let list = request
            .resolve(&workspace, &case["result"])
            .unwrap()
            .unwrap();
        let expected = byte(&case["range"][0])..byte(&case["range"][1]);
        assert_eq!(list.range, expected, "{name}");
        if name == "empty-list" {
            assert!(list.items().is_empty());
        } else {
            for mode in [CompletionEditMode::Insert, CompletionEditMode::Replace] {
                let plan = list.plan(&workspace, 0, mode).unwrap();
                assert_eq!(
                    plan.changes.changes().collect::<Vec<_>>(),
                    [(&expected, "replacement")],
                    "{name}"
                );
            }
        }
    }
}

#[test]
fn removing_the_joiner_invalidates_the_range_less_completion() {
    let uri = "file:///fixture.txt";
    let doc = "head\na\u{200d}+b!";
    let mut workspace = open(uri, doc);
    let request =
        completion_request(&workspace, uri, doc.len() - 1, CompletionTrigger::Invoked).unwrap();
    let change = |workspace: &mut DocumentWorkspace, range: Range<usize>, insert| {
        let changes = ChangeSet::single(Change::new(range, insert)).unwrap();
        workspace.record_change(uri, &changes).unwrap();
    };
    // Rebase an untouched word onto the current draft before using the reply.
    change(&mut workspace, 0..0, "😀");
    workspace.sync(SyncKind::Incremental).unwrap();
    let result = json!([{"label": "replacement"}]);
    let list = request.resolve(&workspace, &result).unwrap().unwrap();
    let joiner = '\u{200d}';
    let join = "😀".len() + doc.find(joiner).unwrap();
    change(&mut workspace, join..join + joiner.len_utf8(), "");
    assert!(matches!(
        request.resolve(&workspace, &result),
        Err(FeatureError::StaleResponse { .. })
    ));
    assert!(matches!(
        list.plan(&workspace, 0, CompletionEditMode::Insert),
        Err(FeatureError::StaleResponse { .. })
    ));
}
