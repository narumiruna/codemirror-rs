use std::ops::Range;

use codemirror_lsp_client::{LspError, Utf16DocumentEvent, Utf16LspClient};
use codemirror_state::utf16::{
    ChangePermission, ChangeSpec, EditorSelection, EditorState, Extension, StateConfig, Text,
    TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};

const A: &str = "file:///memory/a.txt";
const B: &str = "file:///memory/b.txt";

fn view(extension: Extension, lines: &[&[u16]]) -> EditorView {
    let doc = Text::from_lines(lines).unwrap();
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            extension,
        )
        .unwrap(),
    )
}

fn edit(view: &mut EditorView, changes: &[(Range<usize>, &[u16])]) {
    let specs = changes
        .iter()
        .map(|(range, units)| ChangeSpec {
            range: range.clone(),
            insert: TextInput::Units(units),
        })
        .collect::<Vec<_>>();
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Specs(&specs)),
        ..TransactionSpec::default()
    }])
    .unwrap();
}

fn unpack(value: &Value) -> Text {
    let lines: Vec<(Vec<u16>, usize)> = serde_json::from_value(value.clone()).unwrap();
    let expanded: Vec<_> = lines
        .into_iter()
        .map(|(mut units, pad)| {
            units.resize(units.len() + pad, b'x'.into());
            units
        })
        .collect();
    Text::from_lines(&expanded.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

#[test]
fn matches_pinned_view_lifecycle_and_exact_wire_bytes() {
    let mut rows = include_str!("fixtures/utf16_client_lifecycle.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pins = header["pins"].as_array().unwrap();
    assert!(
        pins.iter()
            .any(|pin| pin[0] == "@codemirror/lsp-client" && pin[1] == "6.3.1")
    );
    for pin in pins {
        let entry = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|key| manifest[key].as_array().unwrap())
            .find(|entry| entry["name"] == pin[0])
            .unwrap();
        assert_eq!(
            *pin,
            json!([entry["name"], entry["version"], entry["integrity"]])
        );
    }
    let mut check = |client: &mut Utf16LspClient, step: &str, views: &[&EditorView]| {
        let row = rows.next().unwrap();
        assert_eq!(row["step"], step);
        let actual: Vec<_> = client
            .flush()
            .unwrap()
            .iter()
            .map(Utf16DocumentEvent::to_json)
            .collect();
        assert_eq!(json!(actual), row["wire"], "{step}: wire");
        let files = row["files"].as_array().unwrap();
        assert_eq!(files.len(), views.len());
        for (expected, view) in files.iter().zip(views) {
            let id = client.document_id(view).unwrap();
            assert_eq!(id.uri(), expected[0]);
            client.with_workspace(|workspace| {
                let file = workspace.file(&id).unwrap();
                assert_eq!(
                    json!(file.version()),
                    expected[1],
                    "{step}: version for {}",
                    id.uri()
                );
                assert_eq!(file.synced(), &unpack(&expected[2]), "{step}: synced text");
                assert_eq!(file.draft(), &unpack(&expected[3]), "{step}: draft");
            });
        }
    };

    let mut client = Utf16LspClient::default();
    let mut a = view(
        client.plugin(A, "fixture-a"),
        &[&[0xd83d, 0xde00, 0xd800, 13, 10], &vec![120; 1018]],
    );
    let mut b = view(client.plugin(B, "fixture-b"), &[&[122, 0xdc00]]);
    let b_old = client.document_id(&b).unwrap();
    edit(&mut b, &[(0..1, &[124])]);
    check(&mut client, "offline", &[&a, &b]);

    client.connecting().unwrap();
    edit(&mut a, &[(1..2, &[81])]);
    check(&mut client, "cold-paused", &[&a, &b]);
    drop(b);
    let mut b = view(client.plugin(B, "fixture-new"), &[&[0xdc00]]);
    assert!(client.with_workspace(|workspace| workspace.file(&b_old).is_none()));
    edit(&mut b, &[(0..0, &[85])]);
    check(&mut client, "cold-paused-reopen", &[&a, &b]);
    client
        .connected(&json!({"textDocumentSync": {"openClose": false, "change": 2}}))
        .unwrap();
    check(&mut client, "cold-ready", &[&a, &b]);

    edit(&mut a, &[(4..5, &[0xdc00]), (7..8, &[90])]);
    check(&mut client, "incremental", &[&a, &b]);
    client.disconnected();
    client.connecting().unwrap();
    edit(&mut a, &[(6..7, &[0xd800])]);
    check(&mut client, "replacement-paused", &[&a, &b]);
    client.connected(&json!({"textDocumentSync": 1})).unwrap();
    check(&mut client, "replacement-ready", &[&a, &b]);
    edit(&mut a, &[(7..8, &[84])]);
    check(&mut client, "full", &[&a, &b]);
    client.disconnected();

    client.connecting().unwrap();
    client.connected(&json!({"textDocumentSync": 0})).unwrap();
    check(&mut client, "disabled-ready", &[&a, &b]);
    edit(&mut a, &[(0..1, &[])]);
    check(&mut client, "disabled-change", &[&a, &b]);
    drop(b);
    drop(a);
    check(&mut client, "disabled-close", &[]);
    assert!(client.flush().unwrap().is_empty());
    assert!(rows.next().is_none());
}

#[test]
fn failed_handshake_discards_the_queue_but_keeps_accepted_drafts() {
    let mut client = Utf16LspClient::default();
    let mut a = view(client.plugin(A, "fixture-a"), &[&[0xd800]]);
    let id = client.document_id(&a).unwrap();
    client.connecting().unwrap();
    assert_eq!(client.connecting(), Err(LspError::AlreadyConnected));
    edit(&mut a, &[(0..0, &[0xdc00])]);
    assert!(client.flush().unwrap().is_empty());
    edit(&mut a, &[(2..2, &[65])]);
    assert!(matches!(
        client.connected(&json!({"positionEncoding": "utf-8"})),
        Err(LspError::UnsupportedPositionEncoding(_))
    ));
    client.disconnected();
    assert!(client.flush().unwrap().is_empty());
    client.with_workspace(|workspace| {
        let file = workspace.file(&id).unwrap();
        assert_eq!(file.version(), 1);
        assert_eq!(file.synced().to_units(), [0xdc00, 0xd800]);
        assert_eq!(file.draft().to_units(), [0xdc00, 0xd800, 65]);
    });
    client.connected(&json!({"textDocumentSync": 1})).unwrap();
    assert_eq!(
        client.connected(&json!({})),
        Err(LspError::AlreadyConnected)
    );
    let events = client.flush().unwrap();
    assert!(matches!(&events[..], [
        Utf16DocumentEvent::DidOpen {version: 1, text, ..},
        Utf16DocumentEvent::DidChange {version: 2, content_changes, ..},
    ] if text == &[0xdc00, 0xd800] && content_changes.len() == 1 && content_changes[0].text == [0xdc00, 0xd800, 65]));
}

#[test]
fn plugin_removal_closes_only_its_own_lifetime_and_rebinding_opens_the_accepted_state() {
    let mut client = Utf16LspClient::default();
    let binding = client.plugin(A, "fixture-a");
    let mut a = view(binding.clone(), &[&[0xd800]]);
    let old_id = client.document_id(&a).unwrap();
    assert!(Utf16LspClient::default().document_id(&a).is_none());
    client.connected(&json!({"textDocumentSync": 1})).unwrap();
    assert_eq!(client.flush().unwrap().len(), 1);

    let duplicate = view(client.plugin(A, "fixture-duplicate"), &[&[65]]);
    assert!(client.document_id(&duplicate).is_none());
    drop(duplicate);
    assert!(client.flush().unwrap().is_empty());

    let config = Extension::group([
        binding,
        StateConfig::default()
            .with_change_filter(|_, plan| {
                let rejected = plan
                    .changes
                    .iter_changes(false)
                    .any(|(_, _, text)| text.to_units() == [65]);
                if rejected {
                    ChangePermission::Reject
                } else {
                    ChangePermission::Allow
                }
            })
            .into(),
    ]);
    a.dispatch(&[TransactionSpec {
        effects: &[config.reconfigure()],
        ..TransactionSpec::default()
    }])
    .unwrap();
    assert!(client.flush().unwrap().is_empty());
    edit(&mut a, &[(0..1, &[65])]);
    assert!(client.flush().unwrap().is_empty());
    client.with_workspace(|workspace| {
        let file = workspace.file(&old_id).unwrap();
        assert_eq!(file.draft().to_units(), [0xd800]);
        assert_eq!(file.version(), 0);
    });

    a.dispatch(&[TransactionSpec {
        effects: &[client.plugin(A, "fixture-rebound").reconfigure()],
        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
            range: 0..1,
            insert: TextInput::Units(&[0xdc00]),
        }])),
        ..TransactionSpec::default()
    }])
    .unwrap();
    assert!(client.with_workspace(|workspace| workspace.file(&old_id).is_none()));
    assert!(client.document_id(&a).is_some());
    assert_eq!(
        client.flush().unwrap(),
        [
            Utf16DocumentEvent::DidClose { uri: A.into() },
            Utf16DocumentEvent::DidOpen {
                uri: A.into(),
                language_id: "fixture-rebound".into(),
                version: 1,
                text: vec![0xdc00]
            },
        ]
    );

    a.dispatch(&[TransactionSpec {
        effects: &[Extension::default().reconfigure()],
        ..TransactionSpec::default()
    }])
    .unwrap();
    assert!(client.document_id(&a).is_none());
    drop(a);
    assert_eq!(
        client.flush().unwrap(),
        [Utf16DocumentEvent::DidClose { uri: A.into() }]
    );
}
