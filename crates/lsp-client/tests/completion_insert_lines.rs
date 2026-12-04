use codemirror_lsp_client::{
    DocumentWorkspace, LspClient,
    features::{CompletionEditMode, CompletionTrigger, FeatureError, completion_request},
};
use codemirror_state::{
    Compartment, EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

fn offset(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn apply(view: &mut EditorView<()>, tr: Transaction) {
    view.update(tr, (), |_| (None, ())).unwrap();
}

fn replay(case: &str) {
    let mut rows = include_str!("fixtures/lsp_completion_insert_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(header["integrity"], pin["integrity"]);
    assert_eq!(
        header["package"],
        format!(
            "@codemirror/lsp-client@{}",
            pin["version"].as_str().unwrap()
        )
    );

    let uri = header["uri"].as_str().unwrap();
    let row = rows.find(|row| row["name"] == case).unwrap();
    let caret = offset(&row["caret"]);
    let lines: Vec<_> = row["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect();
    let scope = Compartment::new();
    let policy = row["separator"]
        .as_str()
        .map_or_else(Extension::default, |s| LINE_SEPARATOR.of(s.to_owned()));
    let state = EditorState::create_from_text(
        Text::from_lines(&lines),
        Some(EditorSelection::single(caret, caret)),
        scope.of(policy),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let mut client = LspClient::default();
    client.attach(&mut view, uri, "plaintext").unwrap();
    client.connected(&header["capabilities"]).unwrap();
    let mut wire = client.flush().unwrap();

    let list = client.with_workspace(|ws| {
        let request = completion_request(ws, uri, caret, CompletionTrigger::Invoked).unwrap();
        assert_eq!(request.method(), row["method"]);
        assert_eq!(*request.params(), row["params"]);
        request.resolve(ws, &row["result"]).unwrap().unwrap()
    });
    assert_eq!(
        json!([list.range.start, list.range.end]),
        row["responseRange"]
    );

    let plan = if let Some(s) = row["reconfigure"].as_str() {
        let edits = row["beforeApply"].as_array().unwrap().iter().map(|edit| {
            (
                offset(&edit["from"])..offset(&edit["to"]),
                edit["insert"].as_str().unwrap(),
            )
        });
        let changes = view.state().changes(edits).unwrap();
        apply(&mut view, Transaction::new(changes));
        let effect = scope.reconfigure(LINE_SEPARATOR.of(s.to_owned()));
        apply(&mut view, Transaction::default().with_effects([effect]));
        client.with_workspace(|ws| {
            assert!(matches!(
                list.plan(ws, 0, CompletionEditMode::Insert),
                Err(FeatureError::StaleResponse { .. })
            ));
            let plan = list.plan_reused_insert(ws, 0).unwrap();
            assert_eq!(plan.stale_additional_edits, 1);
            plan
        })
    } else {
        client.with_workspace(|ws| {
            let plan = list.plan(ws, 0, CompletionEditMode::Insert).unwrap();
            assert_eq!(plan, list.plan(ws, 0, CompletionEditMode::Replace).unwrap());
            assert_eq!(plan.stale_additional_edits, 0);
            plan
        })
    };
    assert_eq!(plan.invalid_additional_edits, 0);
    let inserts: Vec<_> = plan
        .changes
        .text_changes()
        .map(|(range, insert)| json!([range.start, range.end, insert.to_lines()]))
        .collect();
    assert_eq!(json!(inserts), row["changes"], "planned logical lines");
    apply(&mut view, Transaction::new(plan.changes));
    assert_eq!(json!(view.state().text().to_lines()), row["accepted"]);
    wire.extend(client.flush().unwrap());
    assert_eq!(json!(wire), row["wire"]);
    assert!(client.flush().unwrap().is_empty());
}

#[test]
fn default_separator_parses_plain_insert_text() {
    replay("default-insert-text");
}

#[test]
fn empty_optional_edit_text_falls_back_to_insert_text() {
    replay("empty-edit-text-falls-back-to-insert");
}

#[test]
fn empty_optional_edit_text_falls_back_to_original_label() {
    replay("empty-edit-text-falls-back-to-label");
}

#[test]
fn explicit_lf_keeps_content_cr() {
    replay("lf-content-cr");
}

#[test]
fn explicit_crlf_keeps_content_lf_and_syncs_the_projected_inserts() {
    replay("crlf-incremental");
}

#[test]
fn reused_completion_uses_current_separator_and_skips_touched_side_edits() {
    replay("reused-after-reconfigure");
}

#[test]
fn raw_attached_and_unattached_plans_keep_literal_insert_bytes() {
    const URI: &str = "file:///memory/raw-completion.txt";
    const INSERT: &str = "a\r\nb\rc";
    let check = |ws: &DocumentWorkspace| {
        let result = json!([{"label": "print", "insertText": INSERT}]);
        let request = completion_request(ws, URI, 2, CompletionTrigger::Invoked).unwrap();
        let list = request.resolve(ws, &result).unwrap().unwrap();
        let plan = list.plan(ws, 0, CompletionEditMode::Insert).unwrap();
        assert_eq!(
            plan.changes.changes().collect::<Vec<_>>(),
            [(&(0..2), INSERT)]
        );
    };
    let mut raw = EditorView::<()>::new(EditorState::new("pr"));
    let mut client = LspClient::default();
    client.attach(&mut raw, URI, "plaintext").unwrap();
    client.with_workspace(check);

    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file(URI, "plaintext", Text::from_lines(&["pr"]))
        .unwrap();
    check(&workspace);
}
