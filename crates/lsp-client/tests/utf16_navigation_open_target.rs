use std::num::NonZeroUsize;

use codemirror_lsp_client::{
    LspError, Position, SyncKind, Utf16DocumentId, Utf16DocumentWorkspace,
    features::{
        FeatureError, Utf16NavigationKind, Utf16NavigationLocation, navigation_request_utf16,
    },
    lsp::Range,
    rpc::{LspEvent, LspSession},
};
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, StateConfig, Text, TextInput,
    TransactionChanges, TransactionSpec,
};
use serde_json::{Value, json};

#[test]
fn open_target_jumps_match_the_pinned_runtime_in_units() {
    let mut rows = include_str!("fixtures/utf16_navigation_open_target.jsonl")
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
    assert_eq!(header["package"], "@codemirror/lsp-client@6.3.1");
    assert_eq!(pin["version"], "6.3.1");
    assert_eq!(header["integrity"], pin["integrity"]);

    let source_uri = header["sourceUri"].as_str().unwrap();
    let target_uri = header["targetUri"].as_str().unwrap();
    let source_doc = fixture_doc(&header["sourceLines"]);
    let target_doc = fixture_doc(&header["targetLines"]);
    let mut cases = Vec::new();
    for row in rows {
        let case_name = row["case"].as_str().unwrap();
        cases.push(case_name.to_owned());
        let mut workspace = Utf16DocumentWorkspace::default();
        let (source, _) = workspace
            .open_file(source_uri, "plaintext", source_doc.clone())
            .unwrap();
        let offset = index(&row["sourceHead"]);
        let mut source_state = editor_at(&source_doc, offset);
        let late = row["late"].as_str();
        let mut target = late.is_none().then(|| {
            workspace
                .open_file(target_uri, "plaintext", target_doc.clone())
                .unwrap()
                .0
        });
        let mut target_state = editor(&target_doc);
        let kind = match row["kind"].as_str().unwrap() {
            "definition" => Utf16NavigationKind::Definition,
            "declaration" => Utf16NavigationKind::Declaration,
            "implementation" => Utf16NavigationKind::Implementation,
            "typeDefinition" => Utf16NavigationKind::TypeDefinition,
            kind => panic!("unexpected navigation kind {kind}"),
        };
        let request = navigation_request_utf16(
            &workspace,
            &source,
            source_state.selection().main().head(),
            kind,
        )
        .unwrap()
        .unwrap();
        assert_eq!(header["capabilities"][request.capability()], true);
        assert_eq!(request.source_offset(), offset);

        let mut session = LspSession::new(NonZeroUsize::MIN);
        let (init, _) = session.initialize(Default::default()).unwrap();
        let initialized = json!({"jsonrpc": "2.0", "id": init.get(),
            "result": {"capabilities": header["capabilities"]}});
        assert!(matches!(
            session.receive(initialized.try_into().unwrap()).unwrap(),
            LspEvent::Initialized(_)
        ));
        let (id, frame) = session
            .request(request.method(), Some(request.params().clone()))
            .unwrap();
        assert_eq!(Value::from(frame), row["request"], "{case_name}");

        let edits = row["edits"].as_array().unwrap();
        for edit in edits.iter().filter(|edit| edit["duringDisplay"] != true) {
            if edit["source"] == true {
                apply_edit(&mut workspace, Some(&source), &mut source_state, edit);
            } else {
                apply_edit(&mut workspace, target.as_ref(), &mut target_state, edit);
            }
        }
        let LspEvent::Resolution(reply) = session
            .receive(row["response"].clone().try_into().unwrap())
            .unwrap()
        else {
            panic!("expected navigation reply for {case_name}");
        };
        assert_eq!(reply.id, id);
        let result = reply.outcome.unwrap();
        let locations = match &result {
            Value::Null => &[],
            Value::Array(locations) => locations.as_slice(),
            _ => std::slice::from_ref(&result),
        }
        .iter()
        .map(|location| Utf16NavigationLocation {
            uri: location["uri"].as_str().unwrap().into(),
            range: (&location["range"]).try_into().unwrap(),
        })
        .collect::<Vec<_>>();
        let jump = request
            .resolve_jump(&workspace, &locations)
            .unwrap_or_else(|err| panic!("{case_name}: {err}"));
        if late.is_some() {
            assert!(jump.is_none());
        }
        let display = request
            .resolve_jump_for_display(&workspace, &locations)
            .unwrap();
        let displayed: Vec<_> = display
            .iter()
            .map(|jump| jump.target_uri())
            .filter(|&uri| uri != source_uri)
            .collect();
        assert_eq!(json!(displayed), row["displayed"], "{case_name}");
        if late == Some("attached") {
            target = Some(
                workspace
                    .open_file(target_uri, "plaintext", target_doc.clone())
                    .unwrap()
                    .0,
            );
        }
        for edit in edits.iter().filter(|edit| edit["duringDisplay"] == true) {
            if edit["source"] == true {
                apply_edit(&mut workspace, Some(&source), &mut source_state, edit);
            } else {
                apply_edit(&mut workspace, target.as_ref(), &mut target_state, edit);
            }
        }
        let actual = display
            .and_then(|display| {
                let uri = display.target_uri();
                let (editor, state) = if uri == source_uri {
                    let mapped = request
                        .resolve_location(&workspace, uri, locations[0].range)
                        .unwrap()
                        .unwrap();
                    assert_eq!(
                        json!([mapped.draft_range.start, mapped.draft_range.end]),
                        row["draftRange"]
                    );
                    (Some(&source), &source_state)
                } else if uri == target_uri {
                    (target.as_ref(), &target_state)
                } else {
                    return None;
                };
                let plan = display
                    .transaction(&workspace, uri, editor, state)
                    .unwrap_or_else(|err| panic!("{case_name}: {err}"))
                    .unwrap();
                if let Some(jump) = jump {
                    let open = jump
                        .transaction(&workspace, editor.unwrap(), state)
                        .unwrap();
                    assert_eq!(open.selection, plan.selection);
                }
                assert!(plan.is_user_event("select.definition"));
                let tr = state
                    .prepare_transaction(&[plan.as_spec()])
                    .unwrap()
                    .apply()
                    .unwrap();
                assert_eq!(tr.state.text(), state.text());
                let main = tr.state.selection().main();
                Some(
                    json!({"uri": uri, "anchor": main.anchor(), "head": main.head(),
                    "scroll": tr.scroll_into_view, "changed": plan.doc_changed()}),
                )
            })
            .into_iter()
            .collect::<Vec<_>>();
        assert_eq!(json!(actual), row["jumps"], "{case_name}");
        let file = target.as_ref().and_then(|id| workspace.file(id));
        if let Some(file) = file {
            assert_eq!(file.draft(), target_state.text());
        }
        assert_eq!(json!(target_state.text().to_lines()), row["targetLines"]);
        assert_eq!(json!(file.map(|file| file.version())), row["targetVersion"]);
        let source = workspace.file(&source).unwrap();
        assert_eq!(source.draft(), source_state.text());
        assert_eq!(json!(source.draft().to_lines()), row["sourceLines"]);
        assert_eq!(json!(source.version()), row["sourceVersion"]);
    }
    assert_eq!(
        cases,
        [
            "source-sync-before-reply",
            "source-sync-during-open-display",
            "source-sync-during-unopened-display",
            "mapped-first",
            "single",
            "open-target-out-of-bounds-end",
            "detached-target-reversed-end",
            "unavailable-first",
            "detached-display",
            "attached-during-display",
            "edited-during-display",
            "empty",
            "null"
        ]
    );
}

#[test]
fn jump_requires_the_original_source_and_target_lifetimes() {
    const SOURCE: &str = "file:///memory/source";
    const TARGET: &str = "file:///memory/target";
    let doc = Text::from_lines(&[&[0xd83d, 0xde00, 13], &[]]).unwrap();
    let state = editor(&doc);
    let mut workspace = Utf16DocumentWorkspace::default();
    let (source, _) = workspace
        .open_file(SOURCE, "plaintext", doc.clone())
        .unwrap();
    let prepare = |workspace: &Utf16DocumentWorkspace| {
        navigation_request_utf16(workspace, &source, 1, Utf16NavigationKind::TypeDefinition)
            .unwrap()
            .unwrap()
    };
    let point = Position {
        line: 0,
        character: 1,
    };
    let target_location = Utf16NavigationLocation {
        uri: TARGET.into(),
        range: Range {
            start: point,
            end: point,
        },
    };
    let locations = [
        target_location.clone(),
        Utf16NavigationLocation {
            uri: SOURCE.into(),
            ..target_location.clone()
        },
    ];
    let before_target_open = prepare(&workspace);
    let (target, _) = workspace
        .open_file(TARGET, "plaintext", doc.clone())
        .unwrap();
    assert!(
        before_target_open
            .resolve_jump(&workspace, &locations)
            .unwrap()
            .is_none()
    );
    let request = prepare(&workspace);
    let jump = request
        .resolve_jump(&workspace, &locations)
        .unwrap()
        .unwrap();
    let stale = |uri: &str, current| FeatureError::StaleResponse {
        uri: uri.into(),
        requested: 0,
        current,
    };
    // Identical text does not let the wrong editor stand in for the target.
    assert_eq!(
        jump.transaction(&workspace, &source, &state).unwrap_err(),
        stale(TARGET, Some(0))
    );
    let flat = Text::from_lines(&[&[0xd83d, 0xde00, 13, 10]]).unwrap();
    assert_eq!(flat.to_units(), doc.to_units());
    assert_eq!(
        jump.transaction(&workspace, &target, &editor(&flat))
            .unwrap_err(),
        stale(TARGET, Some(0))
    );
    let mut foreign = Utf16DocumentWorkspace::default();
    let (new_target, _) = foreign.open_file(TARGET, "plaintext", doc.clone()).unwrap();
    assert_eq!(
        jump.transaction(&workspace, &new_target, &state)
            .unwrap_err(),
        stale(TARGET, Some(0))
    );
    assert_eq!(
        request.resolve_jump(&foreign, &locations).unwrap_err(),
        stale(SOURCE, None)
    );

    let invalid_start = Position {
        line: 0,
        character: 4,
    };
    let invalid = Utf16NavigationLocation {
        range: Range {
            start: invalid_start,
            end: point,
        },
        ..target_location.clone()
    };
    assert_eq!(
        request.resolve_jump(&workspace, &[invalid]).unwrap_err(),
        LspError::InvalidPosition(invalid_start).into()
    );

    workspace.close_file(&target).unwrap();
    assert_eq!(
        request.resolve_jump(&workspace, &locations).unwrap_err(),
        stale(TARGET, None)
    );
    let (reopened, _) = workspace
        .open_file(TARGET, "plaintext", doc.clone())
        .unwrap();
    assert_eq!(
        jump.transaction(&workspace, &reopened, &state).unwrap_err(),
        stale(TARGET, None)
    );
    let request = prepare(&workspace);
    let jump = request
        .resolve_jump(&workspace, &locations)
        .unwrap()
        .unwrap();
    let change = ChangeSet::of(
        doc.len(),
        [Change::new(0..0, Text::from_lines(&[&[33]]).unwrap())],
    )
    .unwrap();
    workspace.record_change(&source, &doc, &change).unwrap();
    assert!(matches!(
        navigation_request_utf16(&workspace, &source, 1, Utf16NavigationKind::TypeDefinition),
        Err(FeatureError::UnsyncedDocument(uri)) if uri == SOURCE
    ));
    assert!(jump.transaction(&workspace, &reopened, &state).is_ok());
    workspace.sync(SyncKind::None).unwrap();
    assert!(jump.transaction(&workspace, &reopened, &state).is_ok());
    workspace.close_file(&source).unwrap();
    workspace.open_file(SOURCE, "plaintext", doc).unwrap();
    assert_eq!(
        request.resolve_jump(&workspace, &locations).unwrap_err(),
        stale(SOURCE, None)
    );
}

#[test]
fn displayed_target_requires_current_lifetimes_and_stored_bounds() {
    const SOURCE: &str = "file:///memory/source";
    const TARGET: &str = "file:///memory/unopened";
    let doc = Text::from_lines(&[&[0xd83d, 0xde00, 13, 10], &[0xd800]]).unwrap();
    let state = editor(&doc);
    let mut workspace = Utf16DocumentWorkspace::default();
    let (source, _) = workspace
        .open_file(SOURCE, "plaintext", doc.clone())
        .unwrap();
    let request = navigation_request_utf16(&workspace, &source, 1, Utf16NavigationKind::Definition)
        .unwrap()
        .unwrap();
    let range = Range {
        start: Position {
            line: 0,
            character: 1,
        },
        end: Position {
            line: 1,
            character: 1,
        },
    };
    let display = |range| {
        request.resolve_jump_for_display(
            &workspace,
            &[Utf16NavigationLocation {
                uri: TARGET.into(),
                range,
            }],
        )
    };
    let jump = display(range).unwrap().unwrap();
    assert!(
        jump.transaction(&workspace, SOURCE, None, &state)
            .unwrap()
            .is_none()
    );
    let at_second_line = display(Range {
        start: range.end,
        end: range.start,
    })
    .unwrap()
    .unwrap();
    let flat = editor(&Text::from_lines(&[&doc.to_units()]).unwrap());
    assert_eq!(flat.text().to_units(), doc.to_units());
    assert_eq!(
        at_second_line
            .transaction(&workspace, TARGET, None, &flat)
            .unwrap_err(),
        LspError::InvalidPosition(range.end).into()
    );

    let (target, _) = workspace
        .open_file(TARGET, "plaintext", doc.clone())
        .unwrap();
    for wrong in [None, Some(&source)] {
        assert!(
            jump.transaction(&workspace, TARGET, wrong, &state)
                .unwrap()
                .is_none()
        );
    }
    assert!(
        jump.transaction(&workspace, TARGET, Some(&target), &flat)
            .unwrap()
            .is_none()
    );
    let plan = jump
        .transaction(&workspace, TARGET, Some(&target), &state)
        .unwrap()
        .unwrap();
    assert_eq!(plan.selection, Some(EditorSelection::single(1, 1)));
    assert!(!plan.doc_changed());

    workspace.close_file(&source).unwrap();
    workspace.open_file(SOURCE, "plaintext", doc).unwrap();
    assert!(
        matches!(jump.transaction(&workspace, TARGET, Some(&target), &state),
        Err(FeatureError::StaleResponse { uri, .. }) if uri == SOURCE)
    );
}

fn index(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn fixture_doc(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn editor(doc: &Text) -> EditorState {
    editor_at(doc, 0)
}

fn editor_at(doc: &Text, head: usize) -> EditorState {
    EditorState::new_with_config(
        TextInput::Text(doc),
        EditorSelection::single(0, head),
        StateConfig::new(&[124, 124], false),
    )
    .unwrap()
}

fn apply_edit(
    workspace: &mut Utf16DocumentWorkspace,
    id: Option<&Utf16DocumentId>,
    state: &mut EditorState,
    edit: &Value,
) {
    let from = index(&edit["from"]);
    let units: Vec<u16> = serde_json::from_value(edit["insert"].clone()).unwrap();
    let changes = ChangeSet::of(
        state.text().len(),
        [Change::new(from..from, state.to_text(&units).unwrap())],
    )
    .unwrap();
    let accepted = state
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&changes)),
            ..TransactionSpec::default()
        }])
        .unwrap();
    if let Some(id) = id {
        workspace
            .record_change(id, state.text(), &accepted.plan().changes)
            .unwrap();
        if edit["sync"] == true {
            assert_eq!(workspace.sync(SyncKind::Incremental).unwrap().len(), 1);
        }
    }
    *state = accepted.apply().unwrap().state;
}
