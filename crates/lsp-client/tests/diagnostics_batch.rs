use codemirror_lint::lint::{for_each_diagnostic, set_diagnostics_for};
use codemirror_lsp_client::{LspClient, rpc::RpcMessage, server_diagnostics};
use codemirror_state::{Change, ChangeSet, EditorState, Transaction};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

fn edit(value: &Value) -> Transaction {
    let (from, to, insert): (usize, usize, String) = serde_json::from_value(value.clone()).unwrap();
    Transaction::new(ChangeSet::single(Change::new(from..to, insert)).unwrap())
}

#[test]
fn push_diagnostics_map_through_composed_view_updates() {
    let mut rows = include_str!("fixtures/lsp_diagnostics_batch.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap());
    let input = rows.next().unwrap();
    let uri = input["uri"].as_str().unwrap();
    let source = input["source"].as_str().unwrap();
    let message = RpcMessage::try_from(input["notification"].clone()).unwrap();
    for row in rows {
        let batched = row["batched"].as_bool().unwrap();
        let mut client = LspClient::default();
        let mut view = EditorView::<()>::new(EditorState::new(source));
        client.attach(&mut view, uri, "plaintext").unwrap();
        client.connected(&input["capabilities"]).unwrap();
        assert_eq!(client.flush().unwrap().len(), 1);
        view.update_batch([edit(&input["prefix"])], ()).unwrap();
        let edits = input["edits"].as_array().unwrap().iter().map(edit);
        if batched {
            view.update_batch(edits, ()).unwrap();
        } else {
            for edit in edits {
                view.update_batch([edit], ()).unwrap();
            }
        }
        let publication = client
            .with_workspace(|workspace| server_diagnostics(workspace, &message).unwrap().unwrap());
        assert_eq!(publication.version, 0);
        view.update_batch(
            [set_diagnostics_for(view.state(), publication.diagnostics)],
            (),
        )
        .unwrap();
        let mut ranges = Vec::new();
        for_each_diagnostic(view.state(), |item| {
            ranges.push([item.range.start, item.range.end])
        });
        assert_eq!(json!(view.state().text().as_str()), row["draft"]);
        assert_eq!(json!(ranges), row["ranges"], "batched={batched}");
    }
}
