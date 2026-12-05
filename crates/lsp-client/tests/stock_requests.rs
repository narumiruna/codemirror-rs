use std::num::NonZeroUsize;

use codemirror_lsp_client::rpc::{LspEvent, LspSession, LspState, RpcError, RpcMessage};
use serde_json::{Map, Value, json};

fn feed(session: &mut LspSession, message: &Value, outgoing: &mut Vec<Value>) -> Option<LspEvent> {
    session
        .receive_stock(message.clone().try_into().unwrap(), |reply| {
            outgoing.push(reply.into());
        })
        .unwrap()
}

#[test]
fn stock_peer_request_replies_do_not_settle_local_requests() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/lsp_stock_requests.jsonl")).unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(
        fixture["pin"],
        json!([pin["name"], pin["version"], pin["integrity"]])
    );

    let mut session = LspSession::new(NonZeroUsize::MIN);
    let params = serde_json::from_value(fixture["wire"][0]["params"].clone()).unwrap();
    let (init, initialize) = session.initialize(params).unwrap();
    let mut outgoing = vec![initialize.into()];
    for request in fixture["initRequests"].as_array().unwrap() {
        assert_eq!(feed(&mut session, request, &mut outgoing), None);
        assert_eq!(session.state(), LspState::Initializing(init));
        assert_eq!(session.server_capabilities(), None);
    }
    let Some(LspEvent::Initialized(initialized)) =
        feed(&mut session, &fixture["initResult"], &mut outgoing)
    else {
        panic!("the real initialize result should still settle");
    };
    assert_eq!(session.state(), LspState::Ready);
    assert_eq!(
        session.server_capabilities(),
        Some(&fixture["initResult"]["result"]["capabilities"])
    );
    outgoing.push(initialized.into());

    let query = &fixture["query"];
    let (pending, sent) = session
        .request(
            query["method"].as_str().unwrap(),
            Some(query["params"].clone()),
        )
        .unwrap();
    outgoing.push(sent.into());
    for request in fixture["readyRequests"].as_array().unwrap() {
        assert_eq!(feed(&mut session, request, &mut outgoing), None);
        assert_eq!(
            session.request("test/probe", None),
            Err(RpcError::PendingLimit)
        );
    }
    for notice in fixture["notices"].as_array().unwrap() {
        assert_eq!(
            feed(&mut session, notice, &mut outgoing),
            Some(LspEvent::Message(notice.clone().try_into().unwrap()))
        );
    }
    let Some(LspEvent::Resolution(result)) =
        feed(&mut session, &fixture["queryResult"], &mut outgoing)
    else {
        panic!("the real hover result should still settle");
    };
    assert_eq!(result.id, pending);
    assert_eq!(result.outcome.unwrap(), fixture["queryResult"]["result"]);
    assert_eq!(json!(outgoing), fixture["wire"]);
    let (next, _) = session.request("test/probe", None).unwrap();
    assert_eq!(next.get(), pending.get() + 1);
}

#[test]
fn raw_routing_and_closed_session_rules_do_not_change() {
    let request =
        RpcMessage::from_json(br#"{"jsonrpc":"2.0","id":"1","method":"test/request"}"#).unwrap();
    let mut session = LspSession::new(NonZeroUsize::MIN);
    assert_eq!(
        session.receive_stock(request.clone(), |_| panic!("no connection")),
        Err(RpcError::InvalidSessionState)
    );
    let (id, _) = session.initialize(Map::new()).unwrap();
    assert_eq!(
        session.receive(request.clone()),
        Ok(LspEvent::Message(request.clone()))
    );
    assert_eq!(session.close(), [id]);
    assert_eq!(
        session.receive_stock(request, |_| panic!("connection closed")),
        Err(RpcError::InvalidSessionState)
    );
}
