//! Compare native jump commands with the SHA-512-verified browser replay.

use std::{ops::Range, time::Duration};

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Transaction,
    lsp::{
        DocumentWorkspace, LanguageServerCommand, LspClient, LspError,
        features::{
            DefinitionTarget, FeatureError, FeatureRequest, jump_to_declaration,
            jump_to_definition, jump_to_implementation, jump_to_type_definition,
        },
        language_server_extensions,
    },
    view::{
        EditorView,
        keymap::{KeyEvent, KeyModifiers, KeyPlatform, KeySequence, Keymap},
    },
};
use serde_json::{Value, json};

type View = EditorView<()>;
type Command = fn(
    &EditorState,
    &DocumentWorkspace,
    &str,
    Option<&Value>,
) -> Result<Option<FeatureRequest<Vec<DefinitionTarget>>>, FeatureError>;

const COMMANDS: [(&str, Command); 4] = [
    ("definition", jump_to_definition),
    ("declaration", jump_to_declaration),
    ("typeDefinition", jump_to_type_definition),
    ("implementation", jump_to_implementation),
];

fn edit(view: &mut View, range: Range<usize>, text: &str) {
    dispatch(
        view,
        Transaction::new(ChangeSet::single(Change::new(range, text)).unwrap()),
    );
}

fn dispatch(view: &mut View, tx: Transaction) {
    view.update(tx, (), |_| (None, ())).unwrap();
}

#[test]
fn matches_pinned_jumps_for_open_workspace_files() {
    let mut traces = include_str!("fixtures/lsp_navigation.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let meta = traces.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(meta["integrity"], pin["integrity"]);
    assert_eq!(
        meta["package"],
        format!(
            "@codemirror/lsp-client@{}",
            pin["version"].as_str().unwrap()
        )
    );
    let bindings: Vec<_> = language_server_extensions()
        .keymap()
        .into_iter()
        .filter(|binding| binding.run == Some(LanguageServerCommand::JumpToDefinition))
        .collect();
    assert_eq!(
        json!(
            bindings
                .iter()
                .map(|b| (&b.key, b.prevent_default))
                .collect::<Vec<_>>()
        ),
        meta["keys"]
    );
    let keymap = Keymap::new(KeyPlatform::Linux, bindings).unwrap();
    let uri = meta["uri"].as_str().unwrap();
    let other_uri = meta["otherUri"].as_str().unwrap();
    let doc = meta["doc"].as_str().unwrap();
    let caps = &meta["capabilities"];
    let mut unbound = View::new(EditorState::new(doc));
    let mut client = LspClient::default();
    let enabled = |caps: &Value| {
        client.with_workspace(|ws| {
            COMMANDS.map(|(_, command)| {
                command(unbound.state(), ws, uri, Some(caps))
                    .unwrap()
                    .is_some()
            })
        })
    };
    assert_eq!(json!(enabled(caps)), meta["withoutPlugin"]);
    client.attach(&mut unbound, uri, "rust").unwrap();
    let off = json!({"definitionProvider": false});
    assert_eq!(
        json!(client.with_workspace(|ws| COMMANDS.map(|(_, command)| {
            command(unbound.state(), ws, uri, Some(&off))
                .unwrap()
                .is_some()
        }))),
        meta["withoutCapability"]
    );

    for step in traces {
        let mut client = LspClient::default();
        let mut source = View::new(EditorState::new(doc));
        let mut other = View::new(EditorState::new(meta["otherDoc"].as_str().unwrap()));
        client.attach(&mut source, uri, "rust").unwrap();
        client.attach(&mut other, other_uri, "rust").unwrap();
        client.connected(caps).unwrap();
        assert_eq!(client.flush().unwrap().len(), 2);
        source
            .set_selection(EditorSelection::single(0, 10))
            .unwrap();
        source.set_focus(true, ()).unwrap();
        if let Some(text) = step["before"].as_str() {
            edit(&mut source, doc.len()..doc.len(), text);
        }
        let queue = client.flush().unwrap();
        let kind = step["command"].as_str().unwrap();
        let (_, command) = COMMANDS.iter().find(|(name, _)| *name == kind).unwrap();
        let prepare = |command: Command| {
            client.with_workspace(|ws| command(source.state(), ws, uri, Some(caps)).unwrap())
        };
        let request = if let Some(key) = step["key"].as_str() {
            let mut request = None;
            let result = keymap.dispatch(
                "editor",
                KeyEvent::new(key, KeyModifiers::default()),
                Duration::ZERO,
                &mut KeySequence::default(),
                |command| {
                    assert_eq!(*command, LanguageServerCommand::JumpToDefinition);
                    request = prepare(jump_to_definition);
                    request.is_some()
                },
            );
            assert_eq!(json!(result.handled), step["accepted"]);
            request.unwrap()
        } else {
            let request = prepare(*command);
            assert_eq!(json!(request.is_some()), step["accepted"]);
            request.unwrap()
        };
        let mut methods: Vec<_> = queue
            .iter()
            .map(|m| m["method"].as_str().unwrap())
            .collect();
        methods.push(request.method());
        assert_eq!(json!(methods), step["order"]);
        assert_eq!(*request.params(), step["params"]);

        for update in step["edits"].as_array().unwrap() {
            let from = usize::try_from(update["byteFrom"].as_u64().unwrap_or(0)).unwrap();
            edit(&mut other, from..from, update["insert"].as_str().unwrap());
            if update["sync"] == true {
                assert_eq!(client.flush().unwrap().len(), 1);
            }
        }
        let name = step["name"].as_str().unwrap();
        let result = &step["result"];
        if name.starts_with("edited-later-location-") {
            client.with_workspace(|ws| {
                // Full results still need every range. Selecting the touched target
                // first is also stale; this must not fall back to the next location.
                let swapped = json!([result[1], result[0]]);
                assert!(matches!(request.resolve(ws, result),
                    Err(FeatureError::StaleResponse { uri, .. }) if uri == other_uri));
                assert!(matches!(request.resolve_jump(ws, &swapped),
                    Err(FeatureError::StaleResponse { uri, .. }) if uri == other_uri));
            });
        }
        let jump = client
            .with_workspace(|ws| request.resolve_jump(ws, result))
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let mut observed = Vec::new();
        if let Some(jump) = jump {
            // Only these two editors are authorized by this host.
            let (editor_uri, view) = match jump.target_uri() {
                candidate if candidate == uri => (uri, &mut source),
                candidate if candidate == other_uri => (other_uri, &mut other),
                unexpected => panic!("unauthorized target: {unexpected}"),
            };
            let tx = client
                .with_workspace(|ws| jump.transaction(ws, editor_uri, view.state()))
                .unwrap()
                .unwrap();
            assert_eq!(tx.user_event(), Some("select.definition"));
            let scrolled = tx.scroll_into_view();
            let edited = !tx.changes().is_empty();
            let revision = view.revision();
            dispatch(view, tx);
            let selection = view.state().selection().main();
            assert_eq!(view.take_scroll_target().unwrap().range, selection);
            assert_eq!(view.revision(), revision);
            observed.push(
                json!({"uri":editor_uri, "scrollIntoView":scrolled, "docChanged":edited,
                "anchor":selection.anchor(), "head":selection.head()}),
            );
        }
        assert_eq!(json!(observed), step["jumps"], "{}", step["name"]);
        assert!(source.focused());
        assert!(!other.focused());
    }
}

const SOURCE: &str = "file:///src.rs";
const TARGET: &str = "file:///target.rs";

fn loc(uri: &str, start: u32, end: u32) -> Value {
    json!({"uri":uri,"range":{"start":{"line":0,"character":start},"end":{"line":0,"character":end}}})
}

#[test]
fn still_validates_all_locations_and_requires_current_source() {
    let mut client = LspClient::default();
    let mut source = View::new(EditorState::new("abc"));
    let mut target = View::new(EditorState::new("😀abc"));
    let caps = json!({"textDocumentSync":2,"definitionProvider":true});
    client.attach(&mut source, SOURCE, "rust").unwrap();
    client.attach(&mut target, TARGET, "rust").unwrap();
    client.connected(&caps).unwrap();
    client.flush().unwrap();
    let request = client.with_workspace(|ws| {
        // Missing capabilities allow preparation, not sending before readiness.
        jump_to_definition(source.state(), ws, SOURCE, None)
            .unwrap()
            .unwrap()
    });
    let first = loc(TARGET, 2, 5);
    for invalid in [loc(TARGET, 2, 6), loc(TARGET, 1, 5), loc("unknown", 9, 1)] {
        assert!(matches!(
            client.with_workspace(|ws| request.resolve_jump(ws, &json!([first, invalid]))),
            Err(FeatureError::Protocol(
                LspError::InvalidPosition(_) | LspError::ReversedRange(_)
            ))
        ));
    }
    edit(&mut source, 0..1, "z");
    client.with_workspace(|ws| {
        assert!(matches!(
            jump_to_definition(source.state(), ws, SOURCE, Some(&caps)),
            Err(FeatureError::UnsyncedDocument(_))
        ));
        assert!(matches!(
            request.resolve_jump(ws, &first),
            Err(FeatureError::StaleResponse { .. })
        ));
    });
}

#[test]
fn dispatch_plan_needs_host_authorization_and_a_live_snapshot() {
    let mut client = LspClient::default();
    let mut source = View::new(EditorState::new("abc"));
    let mut target = View::new(EditorState::new("😀abc"));
    let caps = json!({"textDocumentSync":2,"definitionProvider":{}});
    client.attach(&mut source, SOURCE, "rust").unwrap();
    let attachment = client.attach(&mut target, TARGET, "rust").unwrap();
    client.connected(&caps).unwrap();
    client.flush().unwrap();
    let jump = client.with_workspace(|ws| {
        let request = jump_to_definition(source.state(), ws, SOURCE, Some(&caps))
            .unwrap()
            .unwrap();
        request
            .resolve_jump(ws, &loc(TARGET, 2, 5))
            .unwrap()
            .unwrap()
    });
    edit(&mut target, 0..0, "é\n");
    client.with_workspace(|ws| {
        assert!(
            jump.transaction(ws, SOURCE, target.state())
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            jump.transaction(ws, TARGET, &EditorState::new("😀abc")),
            Err(FeatureError::StaleResponse { .. })
        ));
        assert!(matches!(
            jump.transaction(&DocumentWorkspace::default(), TARGET, target.state()),
            Err(FeatureError::StaleResponse { .. })
        ));
        let tx = jump
            .transaction(ws, TARGET, target.state())
            .unwrap()
            .unwrap();
        assert_eq!(tx.selection(), Some(&EditorSelection::single(7, 7)));
    });
    edit(&mut target, 7..8, "z");
    let check_target_stale = |ws: &DocumentWorkspace, view: &View| {
        assert!(matches!(jump.transaction(ws, TARGET, view.state()),
            Err(FeatureError::StaleResponse { uri, .. }) if uri == TARGET));
    };
    client.with_workspace(|ws| check_target_stale(ws, &target));
    assert!(target.remove_plugin(attachment));
    client.attach(&mut target, TARGET, "rust").unwrap();
    client.with_workspace(|ws| check_target_stale(ws, &target));

    client.flush().unwrap();
    let before_disconnect = client.with_workspace(|ws| {
        let request = jump_to_definition(source.state(), ws, SOURCE, Some(&caps))
            .unwrap()
            .unwrap();
        request
            .resolve_jump(ws, &loc(SOURCE, 0, 3))
            .unwrap()
            .unwrap()
    });
    client.disconnected();
    client.connected(&caps).unwrap();
    assert!(matches!(
        client.with_workspace(|ws| before_disconnect.transaction(ws, SOURCE, source.state())),
        Err(FeatureError::StaleResponse { .. })
    ));
}
