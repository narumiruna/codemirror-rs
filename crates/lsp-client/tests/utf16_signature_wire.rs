use codemirror_lsp_client::lsp::{
    LspError, Utf16DocumentWorkspace,
    features::FeatureError,
    signature::{
        Utf16ServerSignatureHelp, Utf16SignatureEffect, Utf16SignatureTrigger,
        signature_request_utf16,
    },
};
use codemirror_state::utf16::Text;

#[test]
fn retains_unknown_fields_and_nulls_of_the_original_response() {
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace
        .open_file("file:///x", "plaintext", Text::default())
        .unwrap();
    let request = signature_request_utf16(&workspace, &id, 0, Utf16SignatureTrigger::Invoked, None)
        .unwrap()
        .unwrap();
    let raw = r#"{"signatures":[{"label":"a\ud800","documentation":null}, {"label":"b"}],"activeSignature":0,"activeParameter":null,"extra":{"opaque":"\udc00"}}"#;
    let Utf16SignatureEffect::Show(plan) =
        request.resolve_from_json(&workspace, raw, None).unwrap()
    else {
        panic!("expected signature help")
    };
    let displayed = plan.next_signature();
    assert_eq!(displayed.active_index(), 1);
    let request = signature_request_utf16(
        &workspace,
        &id,
        0,
        Utf16SignatureTrigger::ContentChange,
        Some(&displayed),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        request
            .context()
            .active_signature_help()
            .unwrap()
            .active_signature,
        Some(0)
    );
    assert_eq!(
        request.params_json(),
        format!(
            r#"{{"context":{{"triggerKind":3,"isRetrigger":true,"activeSignatureHelp":{raw}}},"position":{{"line":0,"character":0}},"textDocument":{{"uri":"file:///x"}}}}"#
        )
    );
}

#[test]
fn encodes_typed_response_fields_and_isolated_trigger_units() {
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace
        .open_file("file:///x", "plaintext", Text::default())
        .unwrap();
    let request = signature_request_utf16(&workspace, &id, 0, Utf16SignatureTrigger::Invoked, None)
        .unwrap()
        .unwrap();
    let reply = r#"{"signatures":[{"label":"f(😀\ud800)","documentation":{"kind":"markdown","value":"\udc00"},"parameters":[{"label":[3,4],"documentation":"\u0000"},{"label":"\ud800"}],"activeParameter":0}],"activeParameter":1}"#;
    let typed = Utf16ServerSignatureHelp::from_json(reply).unwrap();
    let Utf16SignatureEffect::Show(plan) = request.resolve(&workspace, typed, None).unwrap() else {
        panic!("expected signature help")
    };
    let request = signature_request_utf16(
        &workspace,
        &id,
        0,
        Utf16SignatureTrigger::Character(vec![0xdc00]),
        Some(&plan),
    )
    .unwrap()
    .unwrap();
    assert_eq!(plan.highlight(), Some(3..4));
    assert_eq!(
        request.params_json(),
        format!(
            r#"{{"context":{{"triggerKind":2,"isRetrigger":true,"triggerCharacter":"\udc00","activeSignatureHelp":{reply}}},"position":{{"line":0,"character":0}},"textDocument":{{"uri":"file:///x"}}}}"#
        )
    );
}

#[test]
fn stale_and_malformed_replies_do_not_produce_a_display_plan() {
    for (json, why) in [
        (r#"{"signatures":null}"#, "SignatureHelp.signatures"),
        (
            r#"{"signatures":[],"activeSignature":2147483648}"#,
            "activeSignature",
        ),
        (
            r#"{"signatures":[{"label":1}]}"#,
            "SignatureInformation.label",
        ),
        (
            r#"{"signatures":[{"label":"f()","parameters":[{"label":[1,2,3]}]}]}"#,
            "ParameterInformation.label",
        ),
        (
            r#"{"signatures":[{"label":"f()","documentation":{"kind":"html","value":"x"}}]}"#,
            "MarkupContent.kind",
        ),
        (r#"{"signatures":[{"label":"\u00zz"}]}"#, "SignatureHelp"),
    ] {
        assert_eq!(
            Utf16ServerSignatureHelp::from_json(json),
            Err(LspError::InvalidFormat(why))
        );
    }
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace
        .open_file("file:///x", "plaintext", Text::default())
        .unwrap();
    let request = || {
        signature_request_utf16(&workspace, &id, 0, Utf16SignatureTrigger::Invoked, None)
            .unwrap()
            .unwrap()
    };
    let stale = request();
    let pending = request();
    assert!(matches!(
        stale.resolve_from_json(&workspace, "{", None),
        Err(FeatureError::StaleResponse { .. })
    ));
    let reversed = r#"{"signatures":[{"label":"f()","parameters":[{"label":[1,0]}]}]}"#;
    assert_eq!(
        pending
            .resolve_from_json(&workspace, reversed, None)
            .unwrap_err(),
        LspError::InvalidFormat("ParameterInformation.label").into()
    );
}
