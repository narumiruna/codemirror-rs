use std::{collections::BTreeMap, num::NonZeroUsize};

use codemirror_lsp_client::{
    DocumentWorkspace, LspClient, LspError,
    features::FeatureError,
    rpc::{LspEvent, LspSession, RpcMessage},
    signature::{SignatureEffect, SignaturePlan, SignatureTrigger, signature_request},
};
use codemirror_state::{Change, ChangeSet, EditorSelection, EditorState, Text, Transaction};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

fn number(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

#[test]
fn attached_signature_supersession_matches_the_pinned_peer() {
    let mut rows = include_str!("fixtures/lsp_signature_supersession.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap());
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

    let mut session = LspSession::new(NonZeroUsize::new(8).unwrap());
    // Initialize params are host-supplied. Reuse the captured payload as input.
    let (init_id, init) = session
        .initialize(header["wire"][0]["params"].as_object().unwrap().clone())
        .unwrap();
    let caps = &header["capabilities"];
    let mut client = LspClient::default();
    client.connecting().unwrap();
    let LspEvent::Initialized(initialized) = session
        .receive(RpcMessage::Response {
            id: Some(init_id.into()),
            outcome: Ok(json!({"capabilities": caps})),
        })
        .unwrap()
    else {
        panic!("expected initialized");
    };
    client
        .connected(session.server_capabilities().unwrap())
        .unwrap();

    let uris: Vec<_> = header["uris"]
        .as_array()
        .unwrap()
        .iter()
        .map(|uri| uri.as_str().unwrap())
        .collect();
    let caret = number(&header["caret"]);
    let mut views: Vec<EditorView<()>> = uris
        .iter()
        .map(|&uri| {
            let mut view = EditorView::new(EditorState::new(header["doc"].as_str().unwrap()));
            view.set_selection(EditorSelection::single(caret, caret))
                .unwrap();
            client.attach(&mut view, uri, "plaintext").unwrap();
            view
        })
        .collect();
    let mut wire = vec![Value::from(init), Value::from(initialized)];
    wire.extend(client.flush().unwrap());
    assert_eq!(json!(wire), header["wire"]);

    let mut pending = BTreeMap::new();
    let mut current = [None::<SignaturePlan>, None];
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let mut wire = Vec::new();
        match row["action"].as_str().unwrap() {
            action @ ("invoke" | "type") => {
                let editor = number(&row["editor"]);
                let view = &mut views[editor];
                let trigger = if action == "type" {
                    let at = number(&row["at"]);
                    let insert = row["insert"].as_str().unwrap();
                    let changes = ChangeSet::single(Change::new(at..at, insert)).unwrap();
                    let typing = Transaction::new(changes).with_user_event("input.type");
                    view.update(typing, (), |_| (None, ())).unwrap();
                    SignatureTrigger::automatic([insert], current[editor].is_some(), caps).unwrap()
                } else {
                    SignatureTrigger::Invoked
                };
                wire.extend(client.flush().unwrap());
                let pos = view.state().selection().main().head();
                let request = client.with_workspace(|ws| {
                    signature_request(ws, uris[editor], pos, trigger, current[editor].as_ref())
                        .unwrap()
                });
                let (id, message) = session
                    .request(request.method(), Some(request.params().clone()))
                    .unwrap();
                assert!(pending.insert(id, (editor, request)).is_none());
                wire.push(message.into());
            }
            "reply" => {
                let response = RpcMessage::try_from(row["response"].clone()).unwrap();
                let LspEvent::Resolution(reply) = session.receive(response).unwrap() else {
                    panic!("{name}: expected a resolution");
                };
                let (editor, request) = pending.remove(&reply.id).unwrap();
                let effect = client.with_workspace(|ws| {
                    request.resolve(ws, &reply.outcome.unwrap(), current[editor].as_ref())
                });
                match effect {
                    Ok(SignatureEffect::Keep) | Err(FeatureError::StaleResponse { .. }) => {}
                    Ok(SignatureEffect::Clear) => current[editor] = None,
                    Ok(SignatureEffect::Show(plan)) => current[editor] = Some(plan),
                    Err(error) => panic!("{name}: {error}"),
                }
            }
            other => panic!("unknown action {other}"),
        }
        assert_eq!(json!(wire), row["wire"], "{name} wire");
        let tooltips = client.with_workspace(|ws| {
            current.each_ref().map(|plan| {
                plan.as_ref().map(|plan| {
                    json!({
                        "label": plan.signature().label, "anchor": plan.anchor(ws).unwrap(),
                    })
                })
            })
        });
        assert_eq!(json!(tooltips), row["tooltips"], "{name} tooltips");
    }
    assert!(pending.is_empty());
}

#[test]
fn invalid_preparation_does_not_supersede_an_attached_request() {
    let mut client = LspClient::default();
    let mut view = EditorView::<()>::new(EditorState::new("😀"));
    client
        .attach(&mut view, "file:///memory/a.txt", "plaintext")
        .unwrap();
    client.with_workspace(|ws| {
        let uri = ws.files()[0].uri();
        let pending = signature_request(ws, uri, 4, SignatureTrigger::Invoked, None).unwrap();
        assert_eq!(
            signature_request(ws, uri, 1, SignatureTrigger::Invoked, None).unwrap_err(),
            FeatureError::Protocol(LspError::InvalidByteOffset(1))
        );
        assert_eq!(
            signature_request(ws, uri, 4, SignatureTrigger::ContentChange, None).unwrap_err(),
            FeatureError::Protocol(LspError::InvalidFormat("SignatureHelpContext"))
        );
        assert!(matches!(
            pending.resolve(ws, &Value::Null, None),
            Ok(SignatureEffect::Keep)
        ));
    });
}

#[test]
fn raw_workspace_can_still_track_independent_signature_requests() {
    let mut ws = DocumentWorkspace::default();
    let uri = "file:///memory/a.txt";
    ws.open_file(uri, "plaintext", Text::new("f(x)")).unwrap();
    let first = signature_request(&ws, uri, 1, SignatureTrigger::Invoked, None).unwrap();
    let second = signature_request(&ws, uri, 3, SignatureTrigger::Invoked, None).unwrap();
    for request in [second, first] {
        assert!(matches!(
            request.resolve(&ws, &Value::Null, None),
            Ok(SignatureEffect::Keep)
        ));
    }
}
