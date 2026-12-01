//! Replay stock reference previews and activation with an in-memory RPC peer.

use std::num::NonZeroUsize;

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Transaction,
    lsp::{
        LspClient, Position, PositionIndex,
        references::{find_references, get_reference_panel},
        rpc::{LspEvent, LspSession, RpcId, RpcMessage},
    },
    view::EditorView,
};
use serde_json::{Value, json};

fn dispatch(view: &mut EditorView<()>, transaction: Transaction) {
    view.update(transaction, (), |_| (None, ())).unwrap();
}

fn apply(
    edits: &Value,
    target: &mut EditorView<()>,
    client: &mut LspClient,
    wire: &mut Vec<Value>,
) {
    for edit in edits.as_array().unwrap() {
        // Fixture edits use UTF-16 positions in the single-line current draft.
        let index = PositionIndex::new(target.state().text());
        let offset = |column: &Value| {
            index
                .offset(Position {
                    line: 0,
                    character: u32::try_from(column.as_u64().unwrap()).unwrap(),
                })
                .unwrap()
        };
        let change = Change::new(
            offset(&edit[0])..offset(&edit[1]),
            edit[2].as_str().unwrap(),
        );
        dispatch(target, Transaction::new(ChangeSet::single(change).unwrap()));
        if edit[3] == true {
            wire.extend(client.flush().unwrap().into_iter().map(|message| {
                assert_eq!(message["method"], "textDocument/didChange");
                message["params"].clone()
            }));
        }
    }
}

#[test]
fn reference_previews_and_activation_map_through_target_edits() {
    let mut fixture = include_str!("fixtures/lsp_reference_mapping.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let meta = fixture.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "@codemirror/lsp-client")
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
    let target = meta["target"].as_str().unwrap();
    for case in fixture {
        let name = case["name"].as_str().unwrap();
        let mut view = EditorView::new(EditorState::new(meta["doc"].as_str().unwrap()));
        let mut target_view =
            EditorView::new(EditorState::new(meta["targetDoc"].as_str().unwrap()));
        let anchor = usize::try_from(meta["selection"]["anchor"].as_u64().unwrap()).unwrap();
        dispatch(
            &mut view,
            Transaction::default().with_selection(EditorSelection::single(anchor, anchor)),
        );
        let mut client = LspClient::default();
        client.attach(&mut view, uri, "rust").unwrap();
        client.attach(&mut target_view, target, "rust").unwrap();
        let mut session = LspSession::new(NonZeroUsize::new(2).unwrap());
        let (init_id, _) = session.initialize(Default::default()).unwrap();
        assert!(matches!(
            session.receive(RpcMessage::Response {
                id: Some(init_id.into()),
                outcome: Ok(json!({"capabilities": meta["capabilities"]})),
            }),
            Ok(LspEvent::Initialized(_))
        ));
        client
            .connected(session.server_capabilities().unwrap())
            .unwrap();
        assert_eq!(client.flush().unwrap().len(), 2);
        let request = client.with_workspace(|ws| find_references(view.state(), ws, uri).unwrap());
        let (id, message) = session
            .request(request.method(), Some(request.params().clone()))
            .unwrap();
        assert_eq!(
            message,
            RpcMessage::request(
                RpcId::from(id),
                "textDocument/references",
                Some(case["params"].clone())
            )
            .unwrap(),
            "{name}"
        );
        let mut wire = Vec::new();
        apply(&case["before"], &mut target_view, &mut client, &mut wire);
        let LspEvent::Resolution(reply) = session
            .receive(RpcMessage::Response {
                id: Some(id.into()),
                outcome: Ok(case["result"].clone()),
            })
            .unwrap()
        else {
            panic!("expected reference response: {name}");
        };
        assert_eq!(reply.id, id);
        let transaction = client
            .with_workspace(|ws| request.resolve_panel(view.state(), ws, &reply.outcome.unwrap()))
            .unwrap_or_else(|error| panic!("{name}: {error}"))
            .unwrap();
        dispatch(&mut view, transaction);
        let panel = get_reference_panel(view.state()).unwrap();
        let preview = panel.entries()[0].preview.as_ref().unwrap();
        assert_eq!(
            json!({"line": preview.line_number, "before": preview.before,
                "matched": preview.matched, "after": preview.after}),
            case["preview"],
            "{name}"
        );
        let start = usize::try_from(case["first"].as_u64().unwrap()).unwrap();
        assert_eq!(
            preview.byte_range,
            start..start + preview.matched.len(),
            "{name}"
        );
        for stage in ["first", "latest"] {
            if stage == "latest" {
                apply(&case["after"], &mut target_view, &mut client, &mut wire);
            }
            let (activation_uri, tx) = client.with_workspace(|ws| panel.activate(ws)).unwrap();
            assert_eq!(activation_uri, target, "{name} {stage}");
            assert!(
                tx.scroll_into_view() && tx.changes().is_empty(),
                "{name} {stage}"
            );
            dispatch(&mut target_view, tx);
            assert_eq!(
                json!(target_view.state().selection().main().head()),
                case[stage],
                "{name} {stage}"
            );
        }
        assert_eq!(json!(wire), case["changes"], "{name}");
    }
}
