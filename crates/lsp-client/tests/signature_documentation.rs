use codemirror_lsp_client::lsp::{
    DocumentWorkspace,
    features::Documentation,
    signature::{SignatureEffect, SignatureTrigger, signature_request},
};
use codemirror_state::Text;
use serde_json::{Value, json};

fn open(uri: &str, doc: &str) -> DocumentWorkspace {
    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file(uri, "plaintext", Text::new(doc))
        .unwrap();
    workspace
}

#[test]
fn signature_tooltip_documentation_matches_pinned_overloads() {
    let mut rows = include_str!("fixtures/lsp_signature_documentation.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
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
    let uri = header["uri"].as_str().unwrap();
    let caret = usize::try_from(header["caret"].as_u64().unwrap()).unwrap();
    let workspace = open(uri, header["doc"].as_str().unwrap());
    let request =
        signature_request(&workspace, uri, caret, SignatureTrigger::Invoked, None).unwrap();
    assert_eq!(request.method(), header["method"]);
    assert_eq!(request.params(), &header["params"]);
    let SignatureEffect::Show(mut plan) = request
        .resolve(&workspace, &header["result"], None)
        .unwrap()
    else {
        panic!("expected signature tooltip");
    };
    let cases = [
        "omitted",
        "nonempty",
        "whitespace",
        "structured-empty",
        "empty-string",
    ];
    assert_eq!(plan.signatures().len(), cases.len());
    for (i, name) in cases.into_iter().enumerate() {
        let row = rows.next().unwrap();
        assert_eq!(row["name"], name);
        assert_eq!(plan.active_index(), i);
        assert_eq!(plan.anchor(&workspace).unwrap(), caret);
        assert_eq!(plan.signature().label, row["label"], "{name}");
        let docs = match &plan.signature().documentation {
            Some(Documentation::PlainText(text)) => json!(text),
            None => Value::Null,
            other => panic!("{name}: unexpected documentation: {other:?}"),
        };
        assert_eq!(docs, row["documentation"], "{name}");
        plan = plan.next_signature();
    }
    assert!(rows.next().is_none());
}

#[test]
fn empty_parameter_docs_and_retrigger_payload_stay_intact() {
    let uri = "file:///signature.txt";
    let workspace = open(uri, "f(");
    let request = signature_request(&workspace, uri, 2, SignatureTrigger::Invoked, None).unwrap();
    let reply = json!({"activeParameter": 0, "signatures": [{
        "label": "f(x)", "documentation": "",
        "parameters": [{"label": "x", "documentation": ""}]
    }]});
    let SignatureEffect::Show(plan) = request.resolve(&workspace, &reply, None).unwrap() else {
        panic!("expected signature tooltip");
    };
    assert_eq!(
        plan.active_parameter().unwrap().documentation,
        Some(Documentation::PlainText(String::new()))
    );
    let retrigger =
        signature_request(&workspace, uri, 2, SignatureTrigger::Invoked, Some(&plan)).unwrap();
    assert_eq!(retrigger.params()["context"]["activeSignatureHelp"], reply);
}
