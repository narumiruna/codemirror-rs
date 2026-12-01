use codemirror_lsp_client::{
    DocumentChanges, DocumentWorkspace, FormattingOptions, LspClient, LspError,
    features::FeatureError, formatting_request, rename_request, text_edits,
};
use codemirror_state::{EditorSelection, EditorState, LINE_SEPARATOR, Text, Transaction};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

type View = EditorView<()>;

const OPTIONS: FormattingOptions = FormattingOptions {
    tab_size: 2,
    insert_spaces: true,
};

fn stored(value: &Value) -> Text {
    let lines: Vec<_> = value
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect();
    Text::from_lines(&lines)
}

fn mount(value: &Value, caret: usize) -> View {
    let state = EditorState::create_from_text(
        stored(value),
        Some(EditorSelection::single(caret, caret)),
        LINE_SEPARATOR.of("||".into()),
    )
    .unwrap();
    View::new(state)
}

fn record(view: &mut View, plan: DocumentChanges) -> Value {
    let changes: Vec<_> = plan
        .changes
        .text_changes()
        .map(|(range, insert)| json!([range.start, range.end, insert.to_lines()]))
        .collect();
    view.update(Transaction::new(plan.changes), (), |_| (None, ()))
        .unwrap();
    json!({"lines": view.state().text().to_lines(), "changes": changes,
        "selection": view.state().selection().main().head()})
}

#[test]
fn formatting_and_rename_match_attached_stored_lines() {
    let mut rows = include_str!("fixtures/lsp_edit_text_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let uri = header["uri"].as_str().unwrap();
    let target_uri = header["target"].as_str().unwrap();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let caret: usize = serde_json::from_value(row["offset"].clone()).unwrap();
        let mut source = if name == "raw-format" {
            View::new(EditorState::new(header["raw"].as_str().unwrap()))
        } else {
            mount(&header["sourceLines"], caret)
        };
        let mut target = mount(&header["targetLines"], 0);
        let mut client = LspClient::default();
        client.attach(&mut source, uri, "plaintext").unwrap();
        if name == "rename" {
            client.attach(&mut target, target_uri, "plaintext").unwrap();
        }
        client.connected(&header["capabilities"]).unwrap();
        assert_eq!(json!(client.flush().unwrap()), row["opens"], "{name}");
        let plans = client.with_workspace(|workspace| {
            if name == "rename" {
                let word = source.state().word_range_at(caret).unwrap();
                let request = rename_request(workspace, uri, word.start, "renamed").unwrap();
                assert_eq!(request.method(), row["method"], "{name}");
                assert_eq!(*request.params(), row["params"], "{name}");
                request.resolve(workspace, &row["result"]).unwrap().unwrap()
            } else {
                let request = formatting_request(workspace, uri, OPTIONS).unwrap();
                assert_eq!(request.method(), row["method"], "{name}");
                assert_eq!(*request.params(), row["params"], "{name}");
                vec![
                    request
                        .resolve(workspace, &row["result"])
                        .unwrap_or_else(|err| panic!("{name}: {err}"))
                        .unwrap(),
                ]
            }
        });
        assert_eq!(
            plans.len(),
            row["records"].as_object().unwrap().len(),
            "{name}"
        );
        for plan in plans {
            let expected = &row["records"][&plan.uri];
            let view = if plan.uri == uri {
                &mut source
            } else {
                &mut target
            };
            assert_eq!(record(view, plan), *expected, "{name}");
        }
    }
}

#[test]
fn standalone_edit_requests_keep_protocol_positions_and_payloads() {
    let uri = "file:///memory/standalone.txt";
    let text = Text::from_lines(&["q\r", "xy\r\nword", "tail"]);
    let mut workspace = DocumentWorkspace::default();
    workspace.open_file(uri, "plaintext", text.clone()).unwrap();
    assert_eq!(
        rename_request(&workspace, uri, 2, "name").unwrap_err(),
        FeatureError::Protocol(LspError::InvalidByteOffset(2))
    );
    let result = json!([{"range": {"start": {"line": 2, "character": 0},
        "end": {"line": 2, "character": 4}}, "newText": "X\r\nY"}]);
    let plan = formatting_request(&workspace, uri, OPTIONS)
        .unwrap()
        .resolve(&workspace, &result)
        .unwrap()
        .unwrap();
    assert_eq!(
        plan.changes.changes().collect::<Vec<_>>(),
        [(&(7..11), "X\r\nY")]
    );
    let edits: Vec<_> = result
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row.try_into().unwrap())
        .collect();
    assert_eq!(text_edits(&text, &edits).unwrap(), plan.changes);
}
