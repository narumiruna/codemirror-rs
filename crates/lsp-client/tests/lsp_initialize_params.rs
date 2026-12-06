use std::num::NonZeroUsize;

use codemirror_lsp_client::{
    initialize_params, language_server_extensions,
    rpc::{LspEvent, LspSession, RpcMessage},
};
use serde_json::{Value, json};

#[test]
fn initialize_wire_keeps_pinned_extension_order_and_values() {
    let mut fixture = include_str!("fixtures/lsp_initialize_params.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = fixture.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["name"] == header["pin"][0])
        .unwrap();
    assert_eq!(
        header["pin"],
        json!([pin["name"], pin["version"], pin["integrity"]])
    );
    let rows = fixture.collect::<Vec<_>>();
    // Use the pin's base as an input to isolate the extension overlay behavior.
    let base = &rows[0]["wire"][0]["params"]["capabilities"];
    assert_eq!(rows[0]["label"], "defaults");
    for row in &rows {
        let mut session = LspSession::new(NonZeroUsize::new(4).unwrap());
        let params = initialize_params(
            base.clone(),
            row["rootUri"].as_str(),
            row.get("initializationOptions").cloned(),
            row["capabilities"].as_array().unwrap().iter().cloned(),
        );
        let (id, request) = session.initialize(params).unwrap();
        let LspEvent::Initialized(initialized) = session
            .receive(RpcMessage::Response {
                id: Some(id.into()),
                outcome: Ok(json!({"capabilities": {}})),
            })
            .unwrap()
        else {
            panic!("expected an initialized event");
        };
        assert_eq!(
            json!([Value::from(request), Value::from(initialized)]),
            row["wire"],
            "{}",
            row["label"]
        );
    }
}

#[test]
fn native_defaults_do_not_claim_browser_only_features() {
    let caps = language_server_extensions().client_capabilities();
    let params = initialize_params(caps.clone(), None, None, []);
    assert_eq!(params["capabilities"], caps);
    assert!(params["capabilities"].get("general").is_none());
    assert!(params["capabilities"].get("window").is_none());
    assert_eq!(
        params["capabilities"]["textDocument"]["completion"]["completionItem"]["snippetSupport"],
        false
    );
}
