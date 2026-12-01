//! Pinned hover results, replayed without a language server.

use codemirror_rs::{
    Text,
    lsp::{
        DocumentWorkspace, LspError,
        features::{Documentation, FeatureError, hover_request},
    },
};
use serde_json::{Value, json};

#[test]
fn hover_range_matches_pinned_tooltip() {
    let mut rows = include_str!("fixtures/lsp_hover_range.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap());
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

    let uri = meta["uri"].as_str().unwrap();
    let offset = usize::try_from(meta["offset"].as_u64().unwrap()).unwrap();
    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file(uri, "rust", Text::new(meta["doc"].as_str().unwrap()))
        .unwrap();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let request = hover_request(&workspace, uri, offset).unwrap();
        assert_eq!(request.params(), &row["params"], "{name}");
        let hover = request
            .resolve(&workspace, &row["result"])
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let actual = hover.map_or(Value::Null, |hover| {
            let tooltip = hover.tooltip();
            let [Documentation::PlainText(text)] = hover.contents.as_slice() else {
                panic!("{name}: expected one plain-text hover item");
            };
            json!({"from": tooltip.pos, "to": tooltip.end, "above": tooltip.above, "text": text})
        });
        assert_eq!(actual, row["hover"], "{name}");
    }
}

#[test]
fn hover_still_rejects_a_malformed_non_null_range() {
    let mut workspace = DocumentWorkspace::default();
    let uri = "file:///source.rs";
    workspace.open_file(uri, "rust", Text::new("word")).unwrap();
    let request = hover_request(&workspace, uri, 1).unwrap();
    assert!(matches!(
        request.resolve(
            &workspace,
            &json!({"contents": "hover reply", "range": false})
        ),
        Err(FeatureError::Protocol(LspError::InvalidFormat("Range")))
    ));
}
