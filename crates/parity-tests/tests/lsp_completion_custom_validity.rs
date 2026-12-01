use std::num::NonZeroUsize;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, Transaction,
    lsp::{
        LspClient,
        features::{
            CompletionEditMode, CompletionList, CompletionTrigger, FeatureError,
            completion_request, completion_valid_for,
        },
        rpc::{LspEvent, LspSession, RequestId, RpcMessage},
    },
    view::EditorView,
};
use regex::RegexBuilder;
use serde_json::{Value, json};

const REPLAY: &str = include_str!("fixtures/lsp_completion_custom_validity.jsonl");

fn replay_validity(list: &CompletionList, tests: &Value, expected: &Value, case: &str) {
    let expected = expected["tests"].as_array().unwrap();
    let tests = tests.as_array().unwrap();
    assert_eq!(tests.len(), expected.len());
    for (text, expected) in tests.iter().zip(expected) {
        let text = text.as_str().unwrap();
        assert_eq!(list.valid_for(text), expected.as_bool(), "{case}: {text:?}");
    }
}

#[test]
fn attached_completion_captures_the_pinned_custom_validity_expression() {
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
    let doc = meta["doc"].as_str().unwrap();
    let caret = usize::try_from(meta["caret"].as_u64().unwrap()).unwrap();
    let config = |keys: &Value| {
        Extension::group(keys.as_array().unwrap().iter().map(|key| {
            let key = key.as_str().unwrap();
            let regex = RegexBuilder::new(meta["patterns"][key].as_str().unwrap())
                .unicode(false)
                .case_insensitive(meta["flags"][key] == "i")
                .build()
                .unwrap();
            completion_valid_for(move |text| regex.is_match(text))
        }))
    };
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let compartment = Compartment::new();
        let state =
            EditorState::with_extensions(doc, compartment.of(config(&row["config"]))).unwrap();
        let mut view = EditorView::<()>::new(state);
        let mut client = LspClient::default();
        client.attach(&mut view, uri, "plaintext").unwrap();
        let mut wire = LspSession::new(NonZeroUsize::MIN);
        let (init, _) = wire.initialize(Default::default()).unwrap();
        let reply = |id, result| {
            RpcMessage::try_from(json!({"jsonrpc": "2.0", "id": id, "result": result})).unwrap()
        };
        assert!(matches!(
            wire.receive(reply(
                init.get(),
                json!({"capabilities": meta["capabilities"]})
            )),
            Ok(LspEvent::Initialized(_))
        ));
        client
            .connected(wire.server_capabilities().unwrap())
            .unwrap();
        assert_eq!(client.flush().unwrap()[0]["method"], "textDocument/didOpen");

        let prepare = || {
            client.with_workspace(|workspace| {
                completion_request(workspace, uri, caret, CompletionTrigger::Invoked).unwrap()
            })
        };
        let send = |wire: &mut LspSession, method, params: &Value| {
            let (id, message) = wire.request(method, Some(params.clone())).unwrap();
            let message = Value::from(message);
            assert_eq!(message["method"], "textDocument/completion", "{name}");
            assert_eq!(message["params"], row["params"], "{name}");
            id
        };
        let receive = |wire: &mut LspSession, id: RequestId| {
            let LspEvent::Resolution(result) = wire
                .receive(reply(id.get(), row["response"].clone()))
                .unwrap()
            else {
                panic!("expected a completion reply: {name}");
            };
            assert_eq!(result.id, id);
            result.outcome.unwrap()
        };
        let request = prepare();
        let id = send(&mut wire, request.method(), request.params());
        if let Some(keys) = row.get("reconfigure") {
            view.update(
                Transaction::default().with_effects([compartment.reconfigure(config(keys))]),
                (),
                |_| (None, ()),
            )
            .unwrap();
        }
        let response = receive(&mut wire, id);
        let list = client
            .with_workspace(|workspace| request.resolve(workspace, &response).unwrap().unwrap());
        replay_validity(&list, &meta["tests"], &row["validity"], name);
        if !row["next"].is_null() {
            let next_request = prepare();
            let id = send(&mut wire, next_request.method(), next_request.params());
            let response = receive(&mut wire, id);
            client.with_workspace(|workspace| {
                let list = next_request.resolve(workspace, &response).unwrap().unwrap();
                replay_validity(&list, &meta["tests"], &row["next"], name);
            });
        }
        if let Some(insert) = row["insert"].as_str() {
            let edit = ChangeSet::single(Change::new(caret..caret, insert)).unwrap();
            view.update(Transaction::new(edit), (), |_| (None, ()))
                .unwrap();
            let reused = client.with_workspace(|workspace| list.plan_reused_insert(workspace, 0));
            if let Some(expected) = row["accepted"].as_str() {
                let plan = reused.unwrap_or_else(|error| panic!("{name}: {error}"));
                view.update(Transaction::new(plan.changes), (), |_| (None, ()))
                    .unwrap();
                assert_eq!(view.state().text().as_str(), expected, "{name}");
            } else {
                assert!(
                    matches!(reused, Err(FeatureError::StaleResponse { .. })),
                    "{name}"
                );
            }
        }
    }
}

#[test]
fn a_permissive_custom_rule_does_not_relax_edit_safety() {
    let uri = "file:///fixture.txt";
    let state = EditorState::with_extensions("abc", completion_valid_for(|_| true)).unwrap();
    let mut view = EditorView::<()>::new(state);
    let mut client = LspClient::default();
    client.attach(&mut view, uri, "plaintext").unwrap();
    let list = client.with_workspace(|workspace| {
        completion_request(workspace, uri, 3, CompletionTrigger::Invoked)
            .unwrap()
            .resolve(workspace, &json!([{"label": "replacement"}]))
            .unwrap()
            .unwrap()
    });
    assert_eq!(list.valid_for("\n"), Some(true));
    let edit = ChangeSet::single(Change::new(3..3, "\n")).unwrap();
    view.update(Transaction::new(edit), (), |_| (None, ()))
        .unwrap();
    client.with_workspace(|workspace| {
        assert!(matches!(
            list.plan_reused_insert(workspace, 0),
            Err(FeatureError::StaleResponse { .. })
        ));
        assert!(matches!(
            list.plan(workspace, 0, CompletionEditMode::Insert),
            Err(FeatureError::StaleResponse { .. })
        ));
    });
}
