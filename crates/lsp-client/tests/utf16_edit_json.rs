use codemirror_lsp_client::{LspError, Utf16TextEdit, Utf16WorkspaceEdit};

#[test]
fn null_is_distinct_from_an_empty_edit_result() {
    assert_eq!(Utf16TextEdit::list_from_json(" \r\n null "), Ok(None));
    assert_eq!(Utf16TextEdit::list_from_json("[]"), Ok(Some(Vec::new())));
    assert_eq!(Utf16WorkspaceEdit::from_json("null"), Ok(None));
    assert_eq!(
        Utf16WorkspaceEdit::from_json("{}"),
        Ok(Some(Utf16WorkspaceEdit::Changes(Default::default())))
    );
}

#[test]
fn document_changes_take_precedence_and_keep_versions_and_units() {
    let result = Utf16WorkspaceEdit::from_json(
        r#"{"changes":false,"documentChanges":[
        {"textDocument":{"uri":"two","version":null},"edits":[
          {"range":{"start":{"line":1,"character":2},"end":{"line":1,"character":4}},
           "newText":"\udc00😀\uD800\r\n"}
        ]},
        {"textDocument":{"uri":"one","version":9},"edits":[]}
        ]}"#,
    );
    let Some(Utf16WorkspaceEdit::DocumentChanges(changes)) = result.unwrap() else {
        panic!("expected ordered document changes");
    };
    assert_eq!((&*changes[0].uri, changes[0].version), ("two", None));
    assert_eq!((&*changes[1].uri, changes[1].version), ("one", Some(9)));
    assert_eq!(
        changes[0].edits[0].new_text,
        [0xdc00, 0xd83d, 0xde00, 0xd800, 13, 10]
    );
    assert!(changes[1].edits.is_empty());
}

#[test]
fn malformed_workspace_edit_is_rejected_as_a_whole() {
    for (json, error) in [
        ("[]", LspError::InvalidFormat("WorkspaceEdit")),
        (
            r#"{"documentChanges":null,"changes":{}}"#,
            LspError::InvalidFormat("WorkspaceEdit"),
        ),
        (
            r#"{"changes":[]}"#,
            LspError::InvalidFormat("WorkspaceEdit"),
        ),
        (
            r#"{"documentChanges":[{"textDocument":{"uri":"a","version":1},"edits":[]},{"kind":"delete","uri":"x"}]}"#,
            LspError::UnsupportedWorkspaceEdit("resource operations"),
        ),
        (
            r#"{"documentChanges":[{"textDocument":{"uri":"u","version":null},"edits":[]},{"textDocument":{"uri":"u","version":0},"edits":[]}]}"#,
            LspError::RepeatedDocument("u".into()),
        ),
        (
            r#"{"documentChanges":[{"textDocument":{"uri":"u"},"edits":[]}]}"#,
            LspError::InvalidFormat("TextDocumentEdit"),
        ),
        (
            r#"{"documentChanges":[{"textDocument":{"uri":"u","version":2147483648},"edits":[]}]}"#,
            LspError::InvalidFormat("TextDocumentEdit"),
        ),
        (
            r#"{"changes":{"u":[{"annotationId":null}]}}"#,
            LspError::UnsupportedWorkspaceEdit("annotated text edits"),
        ),
    ] {
        assert_eq!(Utf16WorkspaceEdit::from_json(json), Err(error), "{json}");
    }
}

#[test]
fn malformed_formatting_result_does_not_return_partial_edits() {
    for (json, error) in [
        ("null true", LspError::InvalidFormat("TextEdit[]")),
        (
            r#"[{"newText":"\ud800"}]"#,
            LspError::InvalidFormat("TextEdit"),
        ),
        (
            r#"[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},"newText":"\ud800"},{"newText":"\u00zz"}]"#,
            LspError::InvalidFormat("TextEdit[]"),
        ),
        (
            r#"[{"range":{"start":{"line":0,"character":-1},"end":{"line":0,"character":0}},"newText":"\ud800"}]"#,
            LspError::InvalidFormat("Position"),
        ),
        (
            r#"[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},"newText":null}]"#,
            LspError::InvalidFormat("TextEdit"),
        ),
    ] {
        assert_eq!(Utf16TextEdit::list_from_json(json), Err(error), "{json}");
    }
}
