use codemirror_rs::{
    Text,
    lsp::{
        DocumentWorkspace,
        features::{CompletionList, CompletionTrigger, completion_request},
    },
};
use serde_json::{Value, json};

fn replay(mut check: impl FnMut(&CompletionList, &Value)) {
    let mut records = include_str!("fixtures/lsp_completion_metadata.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = records.next().unwrap();
    let pins: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = pins["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["name"] == "@codemirror/lsp-client")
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
    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file(uri, "plaintext", Text::new(header["doc"].as_str().unwrap()))
        .unwrap();
    let caret = usize::try_from(header["caret"].as_u64().unwrap()).unwrap();
    let request = completion_request(&workspace, uri, caret, CompletionTrigger::Invoked).unwrap();
    for record in records {
        let list = request
            .resolve(&workspace, &record["result"])
            .unwrap()
            .unwrap();
        assert_eq!(
            list.items().len(),
            record["options"].as_array().unwrap().len()
        );
        check(&list, &record);
    }
}

#[test]
fn completion_text_metadata_matches_pinned_option_fallbacks() {
    replay(|list, record| {
        for (item, option) in list
            .items()
            .iter()
            .zip(record["options"].as_array().unwrap())
        {
            let actual = json!({
                "label": item.filter_text.as_deref().unwrap_or(&item.label),
                "displayLabel": item.label,
                "detail": item.detail,
                "sortText": item.sort_text,
                "hasInfo": item.documentation.is_some(),
            });
            let mut expected = option.clone();
            expected.as_object_mut().unwrap().remove("kind");
            assert_eq!(actual, expected, "{} / {}", record["name"], item.label);
            assert_eq!(item.filter_label(), option["label"].as_str().unwrap());
        }
    });
}

#[test]
fn completion_icon_kinds_match_the_pinned_option_types() {
    replay(|list, record| {
        let wire = record["result"].as_array().unwrap();
        let options = record["options"].as_array().unwrap();
        for ((item, wire), option) in list.items().iter().zip(wire).zip(options) {
            assert_eq!(json!(item.kind), wire["kind"]);
            assert_eq!(
                item.option_kind(),
                option["kind"].as_str(),
                "{} / {}",
                record["name"],
                item.label
            );
        }
    });
}
