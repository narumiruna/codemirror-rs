//! Signature reply lifetime against pinned Chromium, with in-memory LSP peers.

use std::num::NonZeroUsize;

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Transaction,
    lsp::{
        LspClient,
        features::FeatureError,
        rpc::{LspEvent, LspSession, RequestId, RpcMessage},
        signature::{
            SignatureEffect, SignaturePlan, SignatureRequest, SignatureTrigger, signature_request,
        },
    },
    view::EditorView,
};
use serde_json::{Map, Value, json};

fn display(client: &LspClient, active: Option<&SignaturePlan>) -> Value {
    active.map_or(Value::Null, |plan| {
        json!({"anchor": client.with_workspace(|ws| plan.anchor(ws)).unwrap(),
            "label": plan.signature().label})
    })
}

fn resolve(
    client: &LspClient,
    rpc: &mut LspSession,
    (id, request): (RequestId, SignatureRequest),
    result: &Value,
    active: &mut Option<SignaturePlan>,
) -> Result<(), FeatureError> {
    let message = json!({"jsonrpc": "2.0", "id": id.get(), "result": result});
    let LspEvent::Resolution(reply) = rpc.receive(message.try_into().unwrap()).unwrap() else {
        panic!("expected a signature response");
    };
    assert_eq!(reply.id, id);
    let result = reply.outcome.unwrap();
    match client.with_workspace(|ws| request.resolve(ws, &result, active.as_ref()))? {
        SignatureEffect::Show(plan) => *active = Some(plan),
        SignatureEffect::Keep => (),
        SignatureEffect::Clear => *active = None,
    }
    Ok(())
}

fn check(name: &str) {
    let mut rows = include_str!("fixtures/lsp_signature_selection.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap());
    let meta = rows.next().unwrap();
    let row = rows.find(|row| row["name"] == name).unwrap();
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

    let byte = |offset: &Value| usize::try_from(offset.as_u64().unwrap()).unwrap();
    let uri = meta["uri"].as_str().unwrap();
    let mut client = LspClient::default();
    let mut view = EditorView::<()>::new(EditorState::new(meta["source"].as_str().unwrap()));
    let mut other = EditorView::<()>::new(EditorState::new("xx"));
    client.attach(&mut view, uri, "plaintext").unwrap();
    client
        .attach(&mut other, meta["otherUri"].as_str().unwrap(), "plaintext")
        .unwrap();
    let caret = byte(&meta["caret"]);
    view.set_selection(EditorSelection::single(caret, caret))
        .unwrap();
    let mut rpc = LspSession::new(NonZeroUsize::MIN);
    let (init, _) = rpc.initialize(Map::new()).unwrap();
    let result =
        json!({"jsonrpc": "2.0", "id": init.get(), "result": {"capabilities": meta["caps"]}});
    assert!(matches!(
        rpc.receive(result.try_into().unwrap()),
        Ok(LspEvent::Initialized(_))
    ));
    client
        .connected(rpc.server_capabilities().unwrap())
        .unwrap();
    assert_eq!(client.flush().unwrap().len(), 2);

    let prepare = |client: &mut LspClient,
                   rpc: &mut LspSession,
                   view: &EditorView<()>,
                   active: Option<&SignaturePlan>,
                   params: Option<&Value>| {
        client.flush().unwrap();
        let caret = view.state().selection().main().head();
        let request = client.with_workspace(|ws| {
            signature_request(ws, uri, caret, SignatureTrigger::Invoked, active).unwrap()
        });
        let (id, message) = rpc
            .request(request.method(), Some(request.params().clone()))
            .unwrap();
        let RpcMessage::Request {
            method,
            params: actual,
            ..
        } = message
        else {
            unreachable!()
        };
        assert_eq!(method, "textDocument/signatureHelp");
        if let Some(expected) = params {
            assert_eq!(actual.as_ref(), Some(expected));
        }
        (id, request)
    };
    let mut active = None;
    let seed = prepare(&mut client, &mut rpc, &view, None, None);
    resolve(&client, &mut rpc, seed, &meta["seed"], &mut active).unwrap();
    assert_eq!(display(&client, active.as_ref()), row["initial"]);
    let request = prepare(
        &mut client,
        &mut rpc,
        &view,
        active.as_ref(),
        Some(&row["params"]),
    );

    let mut transactions = Vec::new();
    for edit in row["edits"].as_array().unwrap() {
        if let Some(prefix) = edit["prefix"].as_str() {
            transactions.push(Transaction::new(
                ChangeSet::single(Change::new(0..0, prefix)).unwrap(),
            ));
        } else if !edit["other"].is_null() {
            let caret = byte(&edit["other"]);
            other
                .set_selection(EditorSelection::single(caret, caret))
                .unwrap();
        } else {
            let caret = byte(&edit["selection"]);
            transactions
                .push(Transaction::default().with_selection(EditorSelection::single(caret, caret)));
        }
    }
    if !transactions.is_empty() {
        view.update_batch(transactions, ()).unwrap();
    }
    assert_eq!(display(&client, active.as_ref()), row["beforeReply"]);
    let reply = resolve(&client, &mut rpc, request, &row["result"], &mut active);
    // The stock peer does not replace or clear the visible tooltip for a dropped reply.
    assert_eq!(
        display(&client, active.as_ref()),
        row["afterReply"],
        "{name}"
    );
    if row["afterReply"] == row["beforeReply"] {
        assert_eq!(
            reply,
            Err(FeatureError::StaleResponse {
                uri: uri.into(),
                requested: 0,
                current: Some(0)
            })
        );
    } else {
        reply.unwrap();
    }
    let fresh = prepare(
        &mut client,
        &mut rpc,
        &view,
        active.as_ref(),
        Some(&row["freshParams"]),
    );
    resolve(&client, &mut rpc, fresh, &meta["fresh"], &mut active).unwrap();
    assert_eq!(display(&client, active.as_ref()), row["afterFresh"]);
}

#[test]
fn drops_reply_when_the_caret_moves() {
    check("moved-caret");
}

#[test]
fn drops_reply_when_the_same_caret_is_explicitly_set() {
    check("same-explicit-caret");
}

#[test]
fn drops_null_reply_without_clearing_the_tooltip() {
    check("null-reply-after-selection");
}

#[test]
fn drops_reply_when_an_edit_batch_sets_the_caret() {
    check("edit-then-selection-in-batch");
}

#[test]
fn keeps_reply_after_an_edit_without_explicit_selection() {
    check("document-only");
}

#[test]
fn keeps_reply_after_selection_in_a_different_editor() {
    check("other-editor-selection");
}
