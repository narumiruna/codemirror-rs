use std::num::NonZeroUsize;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Transaction,
    lsp::{
        LspClient, rename_request,
        rpc::{LspEvent, LspSession},
    },
    view::EditorView,
};
use serde_json::{Map, Value, json};

#[test]
fn in_flight_rename_skips_closed_missing_and_empty_targets() {
    let replay: Value =
        serde_json::from_str(include_str!("fixtures/lsp_rename_target_lifecycle.json")).unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(
        replay["package"],
        format!(
            "@codemirror/lsp-client@{}",
            pin["version"].as_str().unwrap()
        )
    );
    assert_eq!(replay["integrity"], pin["integrity"]);

    let mut rpc = LspSession::new(NonZeroUsize::new(2).unwrap());
    let (init, _) = rpc.initialize(Map::new()).unwrap();
    let response = |id: i32, result: &Value| {
        json!({"jsonrpc": "2.0", "id": id, "result": result})
            .try_into()
            .unwrap()
    };
    assert!(matches!(
        rpc.receive(response(
            init.get(),
            &json!({"capabilities": replay["capabilities"]})
        )),
        Ok(LspEvent::Initialized(_))
    ));
    let docs: Vec<(String, String)> = serde_json::from_value(replay["docs"].clone()).unwrap();
    let mut client = LspClient::default();
    client
        .connected(rpc.server_capabilities().unwrap())
        .unwrap();
    let mut views = docs
        .iter()
        .map(|(uri, text)| {
            let mut view = EditorView::new(EditorState::new(text));
            let id = client.attach(&mut view, uri, "javascript").unwrap();
            (view, id)
        })
        .collect::<Vec<(EditorView<()>, _)>>();
    assert_eq!(json!(client.flush().unwrap()), replay["opened"]);

    let position = usize::try_from(replay["caret"].as_u64().unwrap()).unwrap();
    let word = views[0].0.state().word_range_at(position).unwrap();
    let request = client
        .with_workspace(|workspace| {
            rename_request(
                workspace,
                &docs[0].0,
                word.start,
                replay["newName"].as_str().unwrap(),
            )
        })
        .unwrap();
    let (id, wire) = rpc
        .request(request.method(), Some(request.params().clone()))
        .unwrap();
    assert_eq!(Value::from(wire), replay["request"]);

    let (closed, plugin) = &mut views[2];
    assert!(closed.remove_plugin(*plugin));
    assert_eq!(json!(client.flush().unwrap()), replay["closed"]);
    let prefix = ChangeSet::single(Change::new(0..0, replay["prefix"].as_str().unwrap())).unwrap();
    views[1]
        .0
        .update_batch([Transaction::new(prefix)], ())
        .unwrap();
    let LspEvent::Resolution(reply) = rpc.receive(response(id.get(), &replay["result"])).unwrap()
    else {
        panic!("expected the deferred rename reply");
    };
    assert_eq!(reply.id, id);
    let plan = client
        .with_workspace(|workspace| request.resolve(workspace, &reply.outcome.unwrap()))
        .unwrap()
        .unwrap();
    let mut applied = Vec::new();
    for edit in plan {
        let index = docs.iter().position(|(uri, _)| *uri == edit.uri).unwrap();
        let view = &mut views[index].0;
        view.update_batch([Transaction::new(edit.changes)], ())
            .unwrap();
        applied.push((edit.uri, view.state().text().as_str().to_owned()));
    }
    applied.sort_unstable();
    assert_eq!(json!(applied), replay["applied"]);
    assert_eq!(json!(client.flush().unwrap()), replay["synced"]);
}
