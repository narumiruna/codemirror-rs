use codemirror_lsp_client::{
    DocumentWorkspace, FormattingOptions, LspClient, LspError, features::FeatureError,
    formatting_request,
};
use codemirror_state::{Change, ChangeSet, EditorState, LINE_SEPARATOR, Text, Transaction};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

const URI: &str = "file:///memory/pinned-formatting.txt";
const OPTIONS: FormattingOptions = FormattingOptions {
    tab_size: 2,
    insert_spaces: true,
};

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn unit_at(doc: &Text, byte: usize) -> usize {
    let mut cursor = doc.cursor_range(0, byte).unwrap();
    let mut at = 0;
    while let Some(part) = cursor.next() {
        at += if cursor.line_break() {
            1
        } else {
            units(part).len()
        };
    }
    at
}

fn byte_at(doc: &Text, at: usize) -> usize {
    let source = doc.as_str();
    source
        .char_indices()
        .map(|(byte, _)| byte)
        .chain([doc.len()])
        .find(|&byte| !doc.splits_raw_crlf(byte) && unit_at(doc, byte) == at)
        .unwrap()
}

#[test]
fn pinned_formatting_applies_the_second_map_without_changing_the_checked_request() {
    for line in include_str!("fixtures/lsp_pinned_formatting.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["unitOnly"] == true {
            continue;
        }
        let name = row["name"].as_str().unwrap();
        let raw = row["raw"].as_str();
        let state = if let Some(source) = raw {
            EditorState::new(source)
        } else {
            let lines: Vec<&str> = row["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value.as_str().unwrap())
                .collect();
            EditorState::create_from_text(
                Text::from_lines(&lines),
                None,
                LINE_SEPARATOR.of("||".into()),
            )
            .unwrap()
        };
        let mut view = EditorView::new(state);
        let mut client = LspClient::default();
        client.attach(&mut view, URI, "plaintext").unwrap();
        client
            .connected(&json!({"textDocumentSync": 2, "documentFormattingProvider": true}))
            .unwrap();
        client.flush().unwrap();
        let request = client
            .with_workspace(|workspace| formatting_request(workspace, URI, OPTIONS))
            .unwrap();
        assert_eq!(*request.params(), row["params"], "{name}");
        let doc = view.state().text().clone();
        let changes = ChangeSet::new(
            row["updates"]
                .as_array()
                .unwrap()
                .iter()
                .map(|change| {
                    let at = |key| {
                        byte_at(
                            &doc,
                            usize::try_from(change[key].as_u64().unwrap()).unwrap(),
                        )
                    };
                    let range = at("from")..at("to");
                    let text = change["insert"].as_str().unwrap();
                    if raw.is_some() {
                        Change::new(range, text)
                    } else {
                        Change::from_text(range, view.state().to_text(text))
                    }
                })
                .collect(),
        )
        .unwrap();
        view.update(Transaction::new(changes), (), |_| (None, ()))
            .unwrap();
        if row["sync"] == true {
            client.flush().unwrap();
        }
        let before = view.state().text().clone();
        let plan = client.with_workspace(|workspace| {
            if name == "mapped-twice" || name == "mapped-twice-after-sync" {
                let checked = request.resolve(workspace, &row["edits"]).unwrap().unwrap();
                let mut text = before.clone();
                checked.changes.apply_to(&mut text).unwrap();
                assert_eq!(text.as_str(), "!abXYefg", "{name}: checked path");
            }
            request.resolve_pinned(workspace, &row["edits"])
        });
        if row["rejected"] == true || name == "mapped-in-surrogate-interior" {
            assert!(
                matches!(
                    plan,
                    Err(FeatureError::Protocol(LspError::InvalidChangeSet))
                ),
                "{name}: {plan:?}"
            );
            assert_eq!(view.state().text(), &before, "{name}");
            continue;
        }
        let mut records = Vec::new();
        if let Some(plan) = plan.unwrap() {
            records.extend(plan.changes.text_changes().map(|(range, insert)| {
                json!([
                    unit_at(&before, range.start),
                    unit_at(&before, range.end),
                    insert
                        .to_lines()
                        .iter()
                        .map(|s| units(s))
                        .collect::<Vec<_>>()
                ])
            }));
            view.update(Transaction::new(plan.changes), (), |_| (None, ()))
                .unwrap();
        }
        assert_eq!(json!(records), row["formatRows"], "{name}");
        assert_eq!(
            json!(
                view.state()
                    .text()
                    .to_lines()
                    .iter()
                    .map(|s| units(s))
                    .collect::<Vec<_>>()
            ),
            row["result"],
            "{name}"
        );
    }
}

#[test]
fn pinned_formatting_rejects_other_workspaces_and_reopened_documents() {
    let open = |workspace: &mut DocumentWorkspace| {
        workspace
            .open_file(URI, "plaintext", Text::new("abc"))
            .unwrap();
    };
    let mut original = DocumentWorkspace::default();
    let mut other = DocumentWorkspace::default();
    open(&mut original);
    open(&mut other);
    let request = formatting_request(&original, URI, OPTIONS).unwrap();
    assert!(matches!(
        request.resolve_pinned(&other, &json!([])),
        Err(FeatureError::StaleResponse { .. })
    ));
    original.close_file(URI);
    open(&mut original);
    assert!(matches!(
        request.resolve_pinned(&original, &json!([])),
        Err(FeatureError::StaleResponse { .. })
    ));
}

#[test]
fn pinned_formatting_rejects_a_change_map_that_splits_a_new_crlf() {
    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file(URI, "plaintext", Text::new("aa\rbcd"))
        .unwrap();
    let request = formatting_request(&workspace, URI, OPTIONS).unwrap();
    workspace
        .record_change(URI, &ChangeSet::single(Change::new(3..3, "\n")).unwrap())
        .unwrap();
    let edits = json!([{"range": {"start": {"line": 1, "character": 1}, "end": {"line": 1, "character": 2}}, "newText": "X"}]);
    assert!(matches!(
        request.resolve_pinned(&workspace, &edits),
        Err(FeatureError::Protocol(LspError::InvalidChangeSet))
    ));
    assert_eq!(workspace.file(URI).unwrap().draft().as_str(), "aa\r\nbcd");
}
