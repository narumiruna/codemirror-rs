//! Replay custom workspace display from the SHA-512-pinned browser package.

use codemirror_lsp_client::{
    LspClient, LspError,
    features::{
        FeatureError, jump_to_declaration, jump_to_definition, jump_to_implementation,
        jump_to_type_definition,
    },
};
use codemirror_state::{Change, ChangeSet, EditorSelection, EditorState, Transaction};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

const PIN: &str = "@codemirror/lsp-client";
type View = EditorView<()>;

fn insert(view: &mut View, text: &str) {
    let changes = ChangeSet::single(Change::new(0..0, text)).unwrap();
    view.update(Transaction::new(changes), (), |_| (None, ()))
        .unwrap();
}

#[test]
fn unopened_targets_match_pinned_custom_display_lifecycle() {
    let mut rows = include_str!("fixtures/lsp_navigation_display.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let meta = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == PIN)
        .unwrap();
    assert_eq!(
        meta["package"],
        format!("{PIN}@{}", pin["version"].as_str().unwrap())
    );
    assert_eq!(meta["integrity"], pin["integrity"]);
    let uri = meta["uri"].as_str().unwrap();
    let target_uri = meta["targetUri"].as_str().unwrap();
    let doc = meta["doc"].as_str().unwrap();
    let target_doc = meta["targetDoc"].as_str().unwrap();
    let head = usize::try_from(meta["head"].as_u64().unwrap()).unwrap();
    let mut seen = Vec::new();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        seen.push(name.to_owned());
        let command = match row["kind"].as_str().unwrap() {
            "definition" => jump_to_definition,
            "declaration" => jump_to_declaration,
            "implementation" => jump_to_implementation,
            "typeDefinition" => jump_to_type_definition,
            kind => panic!("unknown command: {kind}"),
        };
        let caps = &meta["capabilities"];
        let mut client = LspClient::default();
        let mut source = View::new(EditorState::new(doc));
        let original_selection = EditorSelection::single(0, head);
        source.set_selection(original_selection.clone()).unwrap();
        source.set_focus(true, ()).unwrap();
        client.attach(&mut source, uri, "javascript").unwrap();
        client.connected(caps).unwrap();
        assert_eq!(
            json!(client.flush().unwrap()),
            json!([row["open"]]),
            "{name}"
        );
        let plan = client.with_workspace(|ws| {
            assert!(ws.file(target_uri).is_none());
            let request = command(source.state(), ws, uri, Some(caps))
                .unwrap()
                .unwrap();
            assert_eq!(request.method(), row["method"], "{name}");
            assert_eq!(*request.params(), row["params"], "{name}");
            let result = &row["result"];
            assert!(
                request.resolve_jump(ws, result).unwrap().is_none(),
                "{name}"
            );
            request.resolve_jump_for_display(ws, result).unwrap()
        });

        let displayed: Vec<_> = plan.iter().map(|jump| jump.target_uri()).collect();
        assert_eq!(json!(displayed), row["displayed"], "{name}");
        let mut jumps = Vec::new();
        assert_eq!(json!(jumps.len()), row["beforeDisplay"], "{name}");
        // Keep any host-opened editor alive through the wire check below.
        let mut editor = None;
        // Only the designated in-memory URI is authorized by the host.
        if let Some(jump) = plan.filter(|jump| jump.target_uri() == target_uri) {
            let target = editor.insert(View::new(EditorState::new(target_doc)));
            if row["attach"] == true {
                client.attach(target, target_uri, "javascript").unwrap();
                client.with_workspace(|ws| {
                    assert!(
                        jump.transaction(ws, target_uri, &EditorState::new("stale"))
                            .unwrap()
                            .is_none()
                    );
                });
            }
            if let Some(prefix) = row["prefix"].as_str() {
                insert(target, prefix);
            }
            let tx = client.with_workspace(|ws| {
                assert!(jump.transaction(ws, uri, source.state()).unwrap().is_none());
                jump.transaction(ws, target_uri, target.state())
                    .unwrap()
                    .unwrap()
            });
            assert_eq!(tx.user_event(), Some("select.definition"));
            let scrolled = tx.scroll_into_view();
            let edited = !tx.changes().is_empty();
            let revision = target.revision();
            target.update(tx, (), |_| (None, ())).unwrap();
            let selection = target.state().selection().main();
            assert_eq!(target.take_scroll_target().unwrap().range, selection);
            assert_eq!(target.revision(), revision);
            assert!(!target.focused());
            jumps.push(
                json!({"uri":target_uri, "anchor":selection.anchor(), "head":selection.head(),
                "scrollIntoView":scrolled, "docChanged":edited}),
            );
        }
        assert_eq!(
            json!(client.flush().unwrap()),
            row["hostMessages"],
            "{name}"
        );
        assert_eq!(json!(jumps), row["jumps"], "{name}");
        assert!(source.focused());
        assert_eq!(*source.state().selection(), original_selection);
    }
    assert_eq!(
        seen,
        [
            "detached",
            "attached-after-reply",
            "declined-first",
            "delayed-current-editor",
            "null",
            "empty"
        ]
    );
}

const SOURCE: &str = "file:///memory/source.js";
const KNOWN: &str = "file:///memory/known.js";
const UNOPENED: &str = "file:///memory/unopened.js";

fn location(uri: &str, from: u32, to: u32) -> Value {
    json!({"uri": uri, "range": {"start": {"line": 0, "character": from},
        "end": {"line": 0, "character": to}}})
}

#[test]
fn opt_in_preserves_validation_and_rechecks_after_display() {
    let mut client = LspClient::default();
    let mut source = View::new(EditorState::new("name"));
    let mut known = View::new(EditorState::new("😀name"));
    let unopened = EditorState::new("😀name");
    let caps = json!({"definitionProvider": true, "textDocumentSync": 2});
    client.attach(&mut source, SOURCE, "javascript").unwrap();
    let attachment = client.attach(&mut known, KNOWN, "javascript").unwrap();
    client.connected(&caps).unwrap();
    client.flush().unwrap();
    let request = client.with_workspace(|ws| {
        jump_to_definition(source.state(), ws, SOURCE, Some(&caps))
            .unwrap()
            .unwrap()
    });
    let existing = location(KNOWN, 2, 6);
    let (mapped, later) = client.with_workspace(|ws| {
        let plan = |result: &Value| {
            request
                .resolve_jump_for_display(ws, result)
                .unwrap()
                .unwrap()
        };
        for result in [location(UNOPENED, 1, 6), location(UNOPENED, 2, 7)] {
            assert!(matches!(
                plan(&result).transaction(ws, UNOPENED, &unopened),
                Err(FeatureError::Protocol(LspError::InvalidPosition(_)))
            ));
        }
        assert!(matches!(
            request.resolve_jump_for_display(ws, &location(UNOPENED, 6, 2)),
            Err(FeatureError::Protocol(LspError::ReversedRange(_)))
        ));
        // Opting into display does not skip validation of later locations.
        let valid = location(UNOPENED, 2, 6);
        assert!(matches!(
            request.resolve_jump_for_display(ws, &json!([valid, location(KNOWN, 0, 7)])),
            Err(FeatureError::Protocol(LspError::InvalidPosition(_)))
        ));
        (plan(&existing), plan(&valid))
    });
    insert(&mut known, "é\n");
    client.with_workspace(|ws| {
        let tx = mapped
            .transaction(ws, KNOWN, known.state())
            .unwrap()
            .unwrap();
        assert_eq!(tx.selection(), Some(&EditorSelection::single(7, 7)));
    });
    assert!(known.remove_plugin(attachment));
    client.with_workspace(|ws| {
        assert!(matches!(mapped.transaction(ws, KNOWN, known.state()),
            Err(FeatureError::StaleResponse { uri, .. }) if uri == KNOWN));
    });
    client.attach(&mut known, KNOWN, "javascript").unwrap();
    client.with_workspace(|ws| {
        assert!(matches!(mapped.transaction(ws, KNOWN, known.state()),
            Err(FeatureError::StaleResponse { uri, .. }) if uri == KNOWN));
        assert!(matches!(request.resolve_jump_for_display(ws, &existing),
            Err(FeatureError::StaleResponse { uri, .. }) if uri == KNOWN));
        assert!(matches!(later.transaction(&codemirror_lsp_client::DocumentWorkspace::default(), UNOPENED, &unopened),
            Err(FeatureError::StaleResponse { uri, .. }) if uri == SOURCE));
    });
    // An edit to the source while the host obtains the target invalidates the plan.
    insert(&mut source, "x");
    client.with_workspace(|ws| {
        assert!(matches!(later.transaction(ws, UNOPENED, &unopened),
            Err(FeatureError::StaleResponse { uri, .. }) if uri == SOURCE));
    });
}
