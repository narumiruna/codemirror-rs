use std::{ops::Range, sync::Arc};

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, Transaction,
    lsp::{
        LspClient,
        features::{CompletionEditMode, CompletionTrigger, FeatureError, completion_request},
    },
    view::EditorView,
    word_characters,
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

#[test]
fn attached_completion_uses_the_pinned_configured_word_range() {
    let mut records = include_str!("fixtures/lsp_completion_word_chars.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let meta = records.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(
        meta["package"],
        format!(
            "@codemirror/lsp-client@{}",
            pin["version"].as_str().unwrap()
        )
    );
    assert_eq!(meta["integrity"], pin["integrity"]);
    let uri = meta["uri"].as_str().unwrap();
    let word_chars: Arc<str> = meta["wordChars"].as_str().unwrap().into();
    let excluded = byte(&meta["excludedLine"]);
    let scope = Compartment::new();
    let extensions = scope.of(word_characters(move |state, at| {
        (state.text().line_at(at)?.number != excluded).then(|| word_chars.clone())
    }));
    let state = EditorState::with_extensions(meta["doc"].as_str().unwrap(), extensions).unwrap();
    let mut view = EditorView::<()>::new(state);
    let mut client = LspClient::default();
    client.attach(&mut view, uri, "plaintext").unwrap();
    client.connected(&meta["capabilities"]).unwrap();
    assert_eq!(client.flush().unwrap().len(), 1);
    for case in records {
        let name = case["name"].as_str().unwrap();
        let request = client.with_workspace(|workspace| {
            completion_request(
                workspace,
                uri,
                byte(&case["caret"]),
                CompletionTrigger::Invoked,
            )
            .unwrap()
        });
        assert_eq!(request.params(), &case["params"], "{name}");
        if case["removeWordChars"].as_bool().unwrap() {
            view.update(
                Transaction::default().with_effects([scope.reconfigure(Extension::default())]),
                (),
                |_| (None, ()),
            )
            .unwrap();
            assert!(client.flush().unwrap().is_empty());
        }
        client.with_workspace(|workspace| {
            let list = request
                .resolve(workspace, &case["result"])
                .unwrap()
                .unwrap();
            let expected = byte(&case["range"][0])..byte(&case["range"][1]);
            assert_eq!(list.range, expected, "{name}");
            assert_eq!(list.items().len(), byte(&case["count"]), "{name}");
            if !list.items().is_empty() {
                for mode in [CompletionEditMode::Insert, CompletionEditMode::Replace] {
                    let plan = list.plan(workspace, 0, mode).unwrap();
                    assert_eq!(
                        plan.changes.changes().collect::<Vec<_>>(),
                        [(&expected, "replacement")],
                        "{name}"
                    );
                }
            }
        });
    }
}

#[test]
fn a_late_completion_maps_the_configured_request_range_and_rejects_touches() {
    let uri = "file:///fixture.txt";
    let doc = "😀 pre-fix!";
    let chars = word_characters(|state, at| {
        (state.text().line_at(at)?.number == 1).then(|| Arc::from("-"))
    });
    let mut view = EditorView::<()>::new(EditorState::with_extensions(doc, chars).unwrap());
    let mut client = LspClient::default();
    client.attach(&mut view, uri, "plaintext").unwrap();
    client.connected(&json!({"textDocumentSync": 2})).unwrap();
    client.flush().unwrap();
    let caret = doc.find("ix").unwrap();
    let request = client.with_workspace(|workspace| {
        completion_request(workspace, uri, caret, CompletionTrigger::Invoked).unwrap()
    });
    let edit = |view: &mut EditorView<()>, range: Range<usize>, text: &str| {
        let changes = ChangeSet::single(Change::new(range, text)).unwrap();
        view.update(Transaction::new(changes), (), |_| (None, ()))
            .unwrap();
    };
    let prefix = "⚡ ";
    edit(&mut view, 0..0, prefix);
    assert_eq!(client.flush().unwrap().len(), 1);
    let result = json!([{"label": "replacement"}]);
    let list =
        client.with_workspace(|workspace| request.resolve(workspace, &result).unwrap().unwrap());
    let start = prefix.len() + doc.find("pre").unwrap();
    assert_eq!(list.range, start..prefix.len() + doc.len() - 1);
    edit(&mut view, start + 1..start + 2, "X");
    client.with_workspace(|workspace| {
        assert!(matches!(
            request.resolve(workspace, &result),
            Err(FeatureError::StaleResponse { .. })
        ));
        assert!(matches!(
            list.plan(workspace, 0, CompletionEditMode::Insert),
            Err(FeatureError::StaleResponse { .. })
        ));
    });

    // Move the word out of the configured scope, and request at the new position.
    edit(&mut view, 0..0, "\n");
    client.flush().unwrap();
    client.with_workspace(|workspace| {
        let request = completion_request(
            workspace,
            uri,
            1 + prefix.len() + caret,
            CompletionTrigger::Invoked,
        )
        .unwrap();
        let list = request.resolve(workspace, &result).unwrap().unwrap();
        let next_word = 1 + prefix.len() + doc.find("fix").unwrap();
        assert_eq!(list.range, next_word..prefix.len() + doc.len());
    });
}
