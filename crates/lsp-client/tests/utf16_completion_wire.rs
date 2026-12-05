use codemirror_lsp_client::{
    LspError,
    features::{
        InsertTextFormat, Utf16CompletionDocumentation, Utf16CompletionEditRange,
        Utf16ServerCompletionList,
    },
};

#[test]
fn decodes_exact_defaults_side_edits_and_empty_overrides() {
    let reply = Utf16ServerCompletionList::from_json(
        r#"{"isIncomplete":false,"itemDefaults":{
            "editRange":{"insert":{"start":{"line":0,"character":1},"end":{"line":0,"character":2}},
                "replace":{"start":{"line":0,"character":1},"end":{"line":0,"character":3}}},
            "insertTextFormat":2,"commitCharacters":["\ud800","😄", ""]
        },"items":[{
            "label":"C\udc00","filterText":null,"insertTextFormat":1,"commitCharacters":[],"additionalTextEdits":[],
            "documentation":"", "command":{"command":"ignored","arguments":["\ud800"]}
        },{
            "label":"item😀", "textEditText":"\udc00",
            "documentation":{"kind":"plaintext","value":"\ud800😀"},
            "additionalTextEdits":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},"newText":"\uD800\r\n"}]
        }]}"#,
    ).unwrap().unwrap();
    assert!(!reply.is_incomplete);
    let Some(Utf16CompletionEditRange::InsertReplace { insert, replace }) =
        reply.default_edit_range
    else {
        panic!("expected an insert/replace default");
    };
    assert_eq!((insert.end.character, replace.end.character), (2, 3));
    assert_eq!(
        reply.default_insert_text_format,
        Some(InsertTextFormat::Snippet)
    );
    assert_eq!(
        reply.default_commit_characters,
        Some(vec![vec![0xd800], vec![0xd83d, 0xde04], vec![]])
    );
    let first = &reply.items[0];
    assert_eq!(first.label, [67, 0xdc00]);
    assert_eq!(first.filter_text, None);
    assert_eq!(first.insert_text_format, Some(InsertTextFormat::PlainText));
    assert_eq!(first.commit_characters, Some(Vec::new()));
    assert_eq!(first.additional_text_edits, Some(Vec::new()));
    assert_eq!(
        first.documentation,
        Some(Utf16CompletionDocumentation::String(Vec::new()))
    );
    let second = &reply.items[1];
    assert_eq!(second.text_edit_text, Some(vec![0xdc00]));
    assert_eq!(second.commit_characters, None);
    assert_eq!(
        second.documentation,
        Some(Utf16CompletionDocumentation::PlainText(vec![
            0xd800, 0xd83d, 0xde00
        ]))
    );
    assert_eq!(
        second.additional_text_edits.as_ref().unwrap()[0].new_text,
        [0xd800, 13, 10]
    );
}

#[test]
fn rejects_malformed_completions_without_a_partial_list() {
    for (json, error) in [
        ("{}", "CompletionList.items"),
        (
            r#"{"items":[],"isIncomplete":1}"#,
            "CompletionList.isIncomplete",
        ),
        (
            r#"{"items":[],"itemDefaults":[]}"#,
            "CompletionList.itemDefaults",
        ),
        (
            r#"[{"label":"\ud800"},{"label":null}]"#,
            "CompletionItem.label",
        ),
        (
            r#"[{"label":"\ud800","kind":2147483648}]"#,
            "CompletionItem.kind",
        ),
        (
            r#"[{"label":"\ud800","insertTextFormat":-1}]"#,
            "completion insertTextFormat",
        ),
        (
            r#"[{"label":"\ud800","commitCharacters":[1]}]"#,
            "completion commitCharacters",
        ),
        (
            r#"[{"label":"\ud800","documentation":{"kind":"html","value":"literal"}}]"#,
            "CompletionItem.documentation",
        ),
        (
            r#"[{"label":"\ud800","textEdit":{"insert":null,"newText":"x"}}]"#,
            "completion insert/replace range",
        ),
        (r#"[{"label":"\uxxxx"}]"#, "CompletionList"),
        ("null []", "CompletionList"),
    ] {
        assert_eq!(
            Utf16ServerCompletionList::from_json(json),
            Err(LspError::InvalidFormat(error)),
            "{json}"
        );
    }
    assert_eq!(Utf16ServerCompletionList::from_json("null"), Ok(None));
    assert_eq!(
        Utf16ServerCompletionList::from_json("[]"),
        Ok(Some(Utf16ServerCompletionList::default()))
    );
}
