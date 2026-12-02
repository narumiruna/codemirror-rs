use codemirror_lsp_client::{
    DocumentWorkspace, LspClient, LspError, Position,
    features::{
        DefinitionTarget, FeatureError, FeatureRequest, declaration_request, definition_request,
        implementation_request, jump_to_declaration, jump_to_definition, jump_to_implementation,
        jump_to_type_definition, type_definition_request,
    },
    lsp::Range,
};
use codemirror_state::{Change, ChangeSet, EditorSelection, EditorState, Text, Transaction};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

type View = EditorView<()>;
type NavigationRequest = FeatureRequest<Vec<DefinitionTarget>>;
type Prepare = fn(&DocumentWorkspace, &str, usize) -> Result<NavigationRequest, FeatureError>;
type Command = fn(
    &EditorState,
    &DocumentWorkspace,
    &str,
    Option<&Value>,
) -> Result<Option<NavigationRequest>, FeatureError>;

fn stored_lines(value: &Value) -> Text {
    let lines: Vec<_> = value
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect();
    Text::from_lines(&lines)
}

fn dispatch(view: &mut View, transaction: Transaction) {
    view.update(transaction, (), |_| (None, ())).unwrap();
}

fn edit(view: &mut View, range: std::ops::Range<usize>, insert: &str) {
    dispatch(
        view,
        Transaction::new(ChangeSet::single(Change::new(range, insert)).unwrap()),
    );
}

#[test]
fn navigation_matches_pinned_requests_and_jumps_on_stored_lines() {
    let mut traces = include_str!("fixtures/lsp_navigation_text_lines.jsonl")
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
    let uri = meta["uri"].as_str().unwrap();
    let target_uri = meta["targetUri"].as_str().unwrap();
    let caps = &meta["capabilities"];
    let mut seen = Vec::new();
    for row in traces {
        let name = row["name"].as_str().unwrap();
        seen.push(name.to_owned());
        let kind = row["kind"].as_str().unwrap();
        let (prepare, command): (Prepare, Command) = match kind {
            "definition" => (definition_request, jump_to_definition),
            "declaration" => (declaration_request, jump_to_declaration),
            "implementation" => (implementation_request, jump_to_implementation),
            "typeDefinition" => (type_definition_request, jump_to_type_definition),
            _ => panic!("unknown navigation kind: {kind}"),
        };
        let state = if row["rawSource"] == true {
            // The upstream string constructor normalizes the line endings.
            EditorState::new(
                row["opens"][0]["params"]["textDocument"]["text"]
                    .as_str()
                    .unwrap(),
            )
        } else {
            EditorState::from_text(stored_lines(&meta["sourceLines"]))
        };
        let mut client = LspClient::default();
        let mut source = View::new(state);
        let mut target = View::new(EditorState::from_text(stored_lines(&meta["targetLines"])));
        let offset = usize::try_from(row["byteOffset"].as_u64().unwrap()).unwrap();
        source
            .set_selection(EditorSelection::single(0, offset))
            .unwrap();
        client.attach(&mut source, uri, "plaintext").unwrap();
        client.attach(&mut target, target_uri, "plaintext").unwrap();
        client.connected(caps).unwrap();
        assert_eq!(json!(client.flush().unwrap()), row["opens"], "{name}");
        let (request, jump) = client.with_workspace(|ws| {
            let request =
                prepare(ws, uri, offset).unwrap_or_else(|error| panic!("{name}: {error}"));
            let jump = command(source.state(), ws, uri, Some(caps))
                .unwrap()
                .unwrap();
            for request in [&request, &jump] {
                assert_eq!(request.method(), row["method"], "{name}");
                assert_eq!(request.capability(), format!("{kind}Provider"), "{name}");
                assert_eq!(*request.params(), row["params"], "{name}");
            }
            (request, jump)
        });
        if let Some(insert) = row["targetInsert"].as_str() {
            edit(&mut target, 0..0, insert);
        }
        let result = &row["result"];
        if name == "location-link" {
            // Upstream does not interpret targetUri as a Location's uri.
            assert_eq!(row["displayed"], json!([null]));
            assert_eq!(row["jumps"], json!([]));
            let invalid = FeatureError::Protocol(LspError::InvalidFormat("Location.uri"));
            client.with_workspace(|ws| {
                assert_eq!(request.resolve(ws, result).unwrap_err(), invalid);
                assert_eq!(jump.resolve_jump(ws, result).unwrap_err(), invalid);
            });
            continue;
        }
        let locations = result
            .as_array()
            .map_or(std::slice::from_ref(result), Vec::as_slice);
        let targets = client.with_workspace(|ws| request.resolve(ws, result).unwrap().unwrap());
        assert_eq!(targets.len(), locations.len(), "{name}");
        for (target, location) in targets.iter().zip(locations) {
            assert_eq!(target.uri, location["uri"], "{name}");
            assert_eq!(target.range, Range::try_from(&location["range"]).unwrap());
        }
        let mapped: Vec<_> = targets
            .iter()
            .map(|item| item.byte_range.as_ref().map(|r| [r.start, r.end]))
            .collect();
        assert_eq!(json!(mapped), row["mapped"], "{name}");

        let plan = client.with_workspace(|ws| jump.resolve_jump(ws, result).unwrap());
        if name == "new-path" {
            // Upstream can ask its host to display a new editor. Native navigation
            // does not open a path, infer its geometry, or fall back to a later result.
            let new_uri = meta["newUri"].as_str().unwrap();
            assert_eq!(row["displayed"], json!([new_uri]));
            assert_eq!(
                row["jumps"],
                json!([{
                    "uri": new_uri, "anchor": 3, "head": 3, "scrollIntoView": true
                }])
            );
            assert!(plan.is_none());
            let mut new = View::new(EditorState::from_text(stored_lines(&meta["newLines"])));
            client.attach(&mut new, new_uri, "plaintext").unwrap();
            assert!(client.with_workspace(|ws| jump.resolve_jump(ws, result).unwrap().is_none()));
            continue;
        }
        let plan = plan.unwrap();
        let editor = if plan.target_uri() == uri {
            &mut source
        } else {
            &mut target
        };
        let tx = client.with_workspace(|ws| {
            plan.transaction(ws, plan.target_uri(), editor.state())
                .unwrap()
                .unwrap()
        });
        assert_eq!(tx.user_event(), Some("select.definition"));
        assert!(tx.changes().is_empty());
        let scroll = tx.scroll_into_view();
        dispatch(editor, tx);
        let selection = editor.state().selection().main();
        assert_eq!(
            json!([{"uri": plan.target_uri(), "anchor": selection.anchor(),
            "head": selection.head(), "scrollIntoView": scroll}]),
            row["jumps"],
            "{name}"
        );
    }
    assert_eq!(
        seen,
        [
            "same-file",
            "mapped-target",
            "stored-source",
            "string-source",
            "new-path",
            "location-link"
        ]
    );
}

const SOURCE: &str = "file:///memory/source.txt";
const TARGET: &str = "file:///memory/target.txt";

fn location(line: u32, from: u32, to: u32) -> Value {
    json!({"uri": TARGET, "range": {
        "start": {"line": line, "character": from}, "end": {"line": line, "character": to}
    }})
}

#[test]
fn navigation_keeps_protocol_geometry_for_raw_and_unattached_files() {
    let source = Text::from_lines(&["s😀\r", "a\r\nword", "end"]);
    let target = Text::from_lines(&["x\ry", "é😀\r\nitem"]);
    let check = |ws: &DocumentWorkspace, use_stored_lines| {
        let request = definition_request(ws, SOURCE, 11).unwrap();
        let position = if use_stored_lines {
            json!({"line": 1, "character": 4})
        } else {
            json!({"line": 2, "character": 1})
        };
        assert_eq!(request.params()["position"], position);
        if !use_stored_lines {
            assert_eq!(
                definition_request(ws, SOURCE, 6).unwrap_err(),
                FeatureError::Protocol(LspError::InvalidByteOffset(6))
            );
        }
        let result = location(3, 0, 4);
        assert_eq!(
            request.resolve(ws, &result).unwrap().unwrap()[0].byte_range,
            Some(12..16)
        );
        let jump = request.resolve_jump(ws, &result).unwrap().unwrap();
        let state = EditorState::from_text(ws.file(TARGET).unwrap().draft().clone());
        let tx = jump.transaction(ws, TARGET, &state).unwrap().unwrap();
        assert_eq!(tx.selection(), Some(&EditorSelection::single(12, 12)));
    };

    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file(SOURCE, "plaintext", source.clone())
        .unwrap();
    workspace
        .open_file(TARGET, "plaintext", target.clone())
        .unwrap();
    check(&workspace, false);

    for use_stored_lines in [false, true] {
        let mut client = LspClient::default();
        let state = if use_stored_lines {
            EditorState::from_text(source.clone())
        } else {
            EditorState::new(source.as_str())
        };
        let mut source = View::new(state);
        let mut target = View::new(EditorState::new(target.as_str()));
        client.attach(&mut source, SOURCE, "plaintext").unwrap();
        client.attach(&mut target, TARGET, "plaintext").unwrap();
        client.with_workspace(|ws| check(ws, use_stored_lines));
    }
}

#[test]
fn stored_navigation_still_rejects_invalid_and_stale_ranges() {
    let mut client = LspClient::default();
    let mut source = View::new(EditorState::from_text(Text::from_lines(&["a\rword"])));
    let mut target = View::new(EditorState::from_text(Text::from_lines(&[
        "x\ry",
        "é😀\r\nitem",
    ])));
    client.attach(&mut source, SOURCE, "plaintext").unwrap();
    client.attach(&mut target, TARGET, "plaintext").unwrap();
    let request = client.with_workspace(|ws| definition_request(ws, SOURCE, 3).unwrap());
    let valid = location(1, 5, 9);
    let jump = client.with_workspace(|ws| {
        // Validate the later Location even though it will not be used for the jump.
        let invalid_position =
            |character| LspError::InvalidPosition(Position { line: 1, character });
        let reversed = location(1, 9, 5);
        let reversed_error = LspError::ReversedRange(Range::try_from(&reversed["range"]).unwrap());
        for (invalid, reason) in [
            (location(1, 2, 9), invalid_position(2)),
            (location(1, 5, 10), invalid_position(10)),
            (reversed, reversed_error),
        ] {
            let result = json!([valid, invalid]);
            let error = FeatureError::Protocol(reason);
            assert_eq!(request.resolve(ws, &result).unwrap_err(), error);
            assert_eq!(request.resolve_jump(ws, &result).unwrap_err(), error);
        }
        request.resolve_jump(ws, &valid).unwrap().unwrap()
    });
    edit(&mut target, 13..14, "X");
    client.with_workspace(|ws| {
        assert!(matches!(request.resolve(ws, &valid), Err(FeatureError::StaleResponse { uri, .. }) if uri == TARGET));
        assert!(matches!(jump.transaction(ws, TARGET, target.state()), Err(FeatureError::StaleResponse { uri, .. }) if uri == TARGET));
    });
    edit(&mut source, 2..3, "W");
    client.with_workspace(|ws| {
        assert_eq!(definition_request(ws, SOURCE, 3).unwrap_err(), FeatureError::UnsyncedDocument(SOURCE.into()));
        assert!(matches!(request.resolve_jump(ws, &valid), Err(FeatureError::StaleResponse { uri, .. }) if uri == SOURCE));
    });
}
