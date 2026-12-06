use codemirror_lsp_client::{
    LspError, Position, SyncKind, Utf16DocumentWorkspace,
    features::{FeatureError, Utf16NavigationKind, Utf16NavigationRange, navigation_request_utf16},
    lsp::Range,
};
use codemirror_state::utf16::{
    Change, ChangePermission, ChangeSet, EditorSelection, EditorState, StateConfig, Text,
    TextInput, TransactionChanges, TransactionSpec,
};
use serde_json::{Value, json};

#[test]
fn same_document_navigation_matches_the_pinned_runtime_in_units() {
    let mut rows = include_str!("fixtures/utf16_navigation.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(pin["version"], "6.3.1");
    assert_eq!(header["package"], "@codemirror/lsp-client@6.3.1");
    assert_eq!(header["integrity"], pin["integrity"]);

    let uri = header["uri"].as_str().unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(header["lines"].clone()).unwrap();
    let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    for kind in [
        Utf16NavigationKind::Definition,
        Utf16NavigationKind::Declaration,
        Utf16NavigationKind::Implementation,
        Utf16NavigationKind::TypeDefinition,
    ] {
        let row = rows.next().unwrap();
        let offset = index(&row["offset"]);
        let config = StateConfig::new(&[124, 124], false).with_change_filter(|_, plan| {
            if plan.is_user_event("blocked") {
                ChangePermission::Reject
            } else {
                ChangePermission::Allow
            }
        });
        let mut state = EditorState::new_with_config(
            TextInput::Text(&doc),
            EditorSelection::single(0, offset),
            config,
        )
        .unwrap();
        let mut workspace = Utf16DocumentWorkspace::default();
        let (id, _) = workspace.open_file(uri, "plaintext", doc.clone()).unwrap();
        let request =
            navigation_request_utf16(&workspace, &id, state.selection().main().head(), kind)
                .unwrap()
                .unwrap();
        assert_eq!(request.method(), row["method"]);
        assert_eq!(request.capability(), row["capability"]);
        assert_eq!(request.params(), &row["params"]);
        assert_eq!(json!(request.version()), row["version"]);
        assert_eq!(request.source_offset(), offset);

        for update in row["updates"].as_array().unwrap() {
            let changes = ChangeSet::of(
                state.text().len(),
                update["changes"].as_array().unwrap().iter().map(|edit| {
                    let units: Vec<u16> = serde_json::from_value(edit["insert"].clone()).unwrap();
                    Change::new(
                        index(&edit["from"])..index(&edit["to"]),
                        state.to_text(&units).unwrap(),
                    )
                }),
            )
            .unwrap();
            let prepared = state
                .prepare_transaction(&[TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&changes)),
                    user_event: update["userEvent"].as_str(),
                    ..TransactionSpec::default()
                }])
                .unwrap();
            let accepted = prepared.plan().changes.clone();
            let next = prepared.apply().unwrap().state;
            workspace
                .record_change(&id, state.text(), &accepted)
                .unwrap();
            state = next;
        }
        let mapped = request
            .resolve_location(&workspace, uri, (&row["location"]).try_into().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(
            json!([mapped.source_range.start, mapped.source_range.end]),
            row["source"]
        );
        assert_eq!(
            json!([mapped.draft_range.start, mapped.draft_range.end]),
            row["draft"]
        );
        assert_eq!(json!(mapped.draft_range.start), row["jump"]);
        let file = workspace.file(&id).unwrap();
        assert_eq!(file.synced(), &doc);
        assert_eq!(file.draft(), state.text());
        assert_eq!(json!(file.draft().to_lines()), row["draftLines"]);
        assert_eq!(file.version(), request.version());
        assert!(file.has_pending_changes());
    }
    assert!(rows.next().is_none());
}

#[test]
fn bounds_and_open_lifetimes_limit_navigation() {
    const URI: &str = "file:///memory/source";
    let doc = Text::from_lines(&[&[0xd83d, 0xde00, 13, 10], &[]]).unwrap();
    let mut workspace = Utf16DocumentWorkspace::default();
    let mut other = Utf16DocumentWorkspace::default();
    let (id, _) = workspace.open_file(URI, "plaintext", doc.clone()).unwrap();
    let (foreign, _) = other.open_file(URI, "plaintext", doc.clone()).unwrap();
    let kind = Utf16NavigationKind::Definition;
    assert!(matches!(
        navigation_request_utf16(&workspace, &foreign, 0, kind),
        Err(FeatureError::Protocol(LspError::MissingDocument(uri))) if uri == URI
    ));
    assert!(
        navigation_request_utf16(&workspace, &id, doc.len() + 1, kind)
            .unwrap()
            .is_none()
    );
    let split = range(0, 1, 0, 1);
    for (offset, line, character) in [
        (0, 0, 0),
        (1, 0, 1),
        (2, 0, 2),
        (3, 0, 3),
        (4, 0, 4),
        (5, 1, 0),
    ] {
        let request = navigation_request_utf16(&workspace, &id, offset, kind)
            .unwrap()
            .unwrap();
        let position = json!({"line": line, "character": character});
        assert_eq!(request.params()["position"], position);
        let range = range(line, character, line, character);
        assert_eq!(
            request.resolve_location(&workspace, URI, range).unwrap(),
            Some(Utf16NavigationRange {
                source_range: offset..offset,
                draft_range: offset..offset,
            })
        );
    }
    let req = navigation_request_utf16(&workspace, &id, 1, kind)
        .unwrap()
        .unwrap();
    assert!(
        req.resolve_location(&workspace, "file:///memory/other", range(3, 0, 3, 0))
            .unwrap()
            .is_none()
    );
    let stale = |current| FeatureError::StaleResponse {
        uri: URI.into(),
        requested: 0,
        current,
    };
    assert_eq!(req.resolve_location(&other, URI, split), Err(stale(None)));

    let delete = ChangeSet::of(doc.len(), [Change::new(0..4, Text::default())]).unwrap();
    workspace.record_change(&id, &doc, &delete).unwrap();
    assert_eq!(
        navigation_request_utf16(&workspace, &id, 0, kind).unwrap_err(),
        FeatureError::UnsyncedDocument(URI.into())
    );
    assert_eq!(
        req.resolve_location(&workspace, URI, split).unwrap(),
        Some(Utf16NavigationRange {
            source_range: 1..1,
            draft_range: 0..0,
        })
    );
    let reversed = range(0, 3, 0, 2); // Both would map to zero.
    for (invalid, error) in [
        (reversed, LspError::ReversedRange(reversed)),
        (
            range(0, 0, 0, 5),
            LspError::InvalidPosition(Position {
                line: 0,
                character: 5,
            }),
        ),
        (
            range(0, 0, 2, 0),
            LspError::InvalidPosition(Position {
                line: 2,
                character: 0,
            }),
        ),
        (
            range(0, u32::MAX, 0, u32::MAX),
            LspError::InvalidPosition(Position {
                line: 0,
                character: u32::MAX,
            }),
        ),
    ] {
        assert_eq!(
            req.resolve_location(&workspace, URI, invalid),
            Err(error.into())
        );
    }
    assert!(workspace.sync(SyncKind::None).unwrap().is_empty());
    assert_eq!(workspace.file(&id).unwrap().version(), 1);
    assert_eq!(req.version(), 0);
    assert_eq!(
        req.resolve_location(&workspace, URI, split).unwrap(),
        Some(Utf16NavigationRange {
            source_range: 1..1,
            draft_range: 0..0,
        })
    );
    workspace.close_file(&id).unwrap();
    assert_eq!(
        req.resolve_location(&workspace, URI, split),
        Err(stale(None))
    );
    let (reopened, _) = workspace.open_file(URI, "plaintext", doc).unwrap();
    assert_eq!(
        req.resolve_location(&workspace, URI, split),
        Err(stale(None))
    );
    assert_eq!(
        navigation_request_utf16(&workspace, &reopened, 1, kind)
            .unwrap()
            .unwrap()
            .version(),
        2
    );
}

fn range(line: u32, character: u32, end_line: u32, end_character: u32) -> Range {
    Range {
        start: Position { line, character },
        end: Position {
            line: end_line,
            character: end_character,
        },
    }
}

fn index(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}
