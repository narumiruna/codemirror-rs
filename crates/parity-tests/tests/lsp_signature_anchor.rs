use std::ops::Range;

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Transaction,
    lsp::{
        LspClient,
        features::FeatureError,
        signature::{
            SignatureEffect, SignaturePlan, SignatureRequest, SignatureTrigger, signature_request,
        },
    },
    view::EditorView,
};
use serde_json::{Value, json};

fn edit(range: Range<usize>, insert: &str) -> Transaction {
    Transaction::new(ChangeSet::single(Change::new(range, insert)).unwrap())
}

fn show(client: &LspClient, request: &SignatureRequest, result: &Value) -> SignaturePlan {
    let effect = client.with_workspace(|workspace| request.resolve(workspace, result, None));
    let SignatureEffect::Show(plan) = effect.unwrap() else {
        panic!("expected a signature plan");
    };
    plan
}

// Captured by fixtures/lsp_signature_anchor.mjs. None of the edits set an
// explicit selection, so the pending request and tooltip can map.
fn check_anchor_replay(name: &str, reply_after: usize, batched: bool) {
    let oracle: Value =
        serde_json::from_str(include_str!("fixtures/lsp_signature_anchor.json")).unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(
        oracle["package"],
        format!(
            "@codemirror/lsp-client@{}",
            pin["version"].as_str().unwrap()
        )
    );
    assert_eq!(oracle["integrity"], pin["integrity"]);
    let step = oracle["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| {
            step["name"] == name && step["replyAfter"] == reply_after && step["batched"] == batched
        })
        .unwrap();
    let byte = |value: &Value| usize::try_from(value.as_u64().unwrap()).unwrap();
    let uri = oracle["uri"].as_str().unwrap();
    let mut client = LspClient::default();
    let mut view: EditorView<()> =
        EditorView::new(EditorState::new(step["source"].as_str().unwrap()));
    client.attach(&mut view, uri, "plaintext").unwrap();
    client.connected(&json!({"textDocumentSync": 2})).unwrap();
    assert_eq!(client.flush().unwrap().len(), 1);
    let caret = byte(&step["requestByte"]);
    view.set_selection(EditorSelection::single(caret, caret))
        .unwrap();
    let request = client.with_workspace(|workspace| {
        signature_request(
            workspace,
            uri,
            view.state().selection().main().head(),
            SignatureTrigger::Invoked,
            None,
        )
        .unwrap()
    });
    assert_eq!(request.params(), &step["params"]);
    let anchor = |active: Option<&SignaturePlan>| {
        active.map(|plan| {
            client
                .with_workspace(|workspace| plan.anchor(workspace))
                .unwrap()
        })
    };
    let mut active = (reply_after == 0).then(|| show(&client, &request, &oracle["result"]));
    let mut anchors = vec![anchor(active.as_ref())];
    let edits = step["edits"].as_array().unwrap().iter().map(|change| {
        edit(
            byte(&change[0])..byte(&change[1]),
            change[2].as_str().unwrap(),
        )
    });
    if batched {
        view.update_batch(edits, ()).unwrap();
        anchors.push(anchor(active.as_ref()));
    } else {
        for edit in edits {
            view.update(edit, (), |_| (None, ())).unwrap();
            anchors.push(anchor(active.as_ref()));
        }
    }
    if reply_after == 2 {
        active = Some(show(&client, &request, &oracle["result"]));
    }
    anchors.push(anchor(active.as_ref()));
    assert_eq!(json!(anchors), step["anchors"]);
    assert_eq!(client.flush().unwrap(), [step["didChange"].clone()]);
}

#[test]
fn visible_signature_keeps_its_anchor_through_adjacent_deletions() {
    check_anchor_replay("adjacent", 0, false);
}

#[test]
fn in_flight_signature_keeps_its_anchor_through_adjacent_deletions() {
    check_anchor_replay("adjacent", 2, false);
}

#[test]
fn visible_signature_keeps_its_anchor_through_a_batch_of_adjacent_deletions() {
    check_anchor_replay("adjacent", 0, true);
}

#[test]
fn in_flight_signature_keeps_its_anchor_through_a_batch_of_adjacent_deletions() {
    check_anchor_replay("adjacent", 2, true);
}

#[test]
fn visible_signature_maps_across_a_covering_deletion() {
    check_anchor_replay("covering", 0, false);
}

#[test]
fn in_flight_signature_maps_across_a_covering_deletion() {
    check_anchor_replay("covering", 2, false);
}

#[test]
fn visible_signature_maps_each_transaction_in_a_covering_batch() {
    check_anchor_replay("covering", 0, true);
}

#[test]
fn in_flight_signature_maps_the_composed_covering_batch() {
    check_anchor_replay("covering", 2, true);
}

#[test]
fn disconnect_invalidates_signature_requests_and_plans() {
    let mut client = LspClient::default();
    let mut view = EditorView::<()>::new(EditorState::new("abc"));
    let uri = "file:///memory/example";
    let capabilities = json!({"textDocumentSync": 2});
    client.attach(&mut view, uri, "plaintext").unwrap();
    client.connected(&capabilities).unwrap();
    let request = client.with_workspace(|workspace| {
        signature_request(workspace, uri, 1, SignatureTrigger::Invoked, None).unwrap()
    });
    let result = json!({"signatures":[{"label":"f(x)"}]});
    let plan = show(&client, &request, &result);
    client.disconnected();
    client.connected(&capabilities).unwrap();
    client.with_workspace(|workspace| {
        assert_eq!(workspace.file(uri).unwrap().version(), 0);
        assert!(matches!(
            plan.anchor(workspace),
            Err(FeatureError::StaleResponse { .. })
        ));
        assert!(matches!(
            request.resolve(workspace, &Value::Null, None),
            Err(FeatureError::StaleResponse { .. })
        ));
        let fresh = signature_request(workspace, uri, 1, SignatureTrigger::Invoked, None).unwrap();
        assert!(matches!(
            fresh.resolve(workspace, &result, None),
            Ok(SignatureEffect::Show(_))
        ));
    });
}
