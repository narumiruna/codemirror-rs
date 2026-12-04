use std::time::{Duration, Instant};

use codemirror_lsp_client::{
    LspError, Position, SyncKind, Utf16ContentChange, Utf16DocumentEvent, Utf16DocumentId,
    Utf16DocumentWorkspace,
    features::{
        FeatureError, Utf16Documentation, Utf16ServerHover, hover_exchange_utf16,
        hover_request_utf16, hover_tooltips_utf16,
    },
    lsp::Range,
};
use codemirror_state::utf16::{Change, ChangeSet, EditorSelection, EditorState, Text, TextInput};
use codemirror_view::view::utf16::tooltips::{
    HoverPointer, HoverSession, HoverSide, HoverTarget, has_hover_tooltips,
};
use serde_json::{Value, json};

#[test]
fn typed_hover_matches_the_pinned_source_except_for_native_guards() {
    let mut rows = include_str!("fixtures/utf16_hover.jsonl")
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
    let doc = text(&header["lines"]);
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let offset = index(&row["offset"]);
        let mut workspace = Utf16DocumentWorkspace::default();
        let (id, _) = workspace.open_file(uri, "plaintext", doc.clone()).unwrap();
        let (other, _) = workspace
            .open_file(
                header["otherUri"].as_str().unwrap(),
                "plaintext",
                Text::default(),
            )
            .unwrap();
        if !row["before"].is_null() {
            record(&mut workspace, &id, &row["before"]);
            assert_eq!(
                hover_request_utf16(&workspace, &id, offset).unwrap_err(),
                FeatureError::UnsyncedDocument(uri.into())
            );
            let flushed = &row["flushed"];
            assert_eq!(flushed["textDocument"]["uri"], uri);
            assert_eq!(
                workspace.sync(SyncKind::Incremental).unwrap(),
                [Utf16DocumentEvent::DidChange {
                    uri: uri.into(),
                    version: serde_json::from_value(flushed["textDocument"]["version"].clone())
                        .unwrap(),
                    content_changes: vec![Utf16ContentChange {
                        range: None,
                        text: units(&flushed["text"])
                    }],
                }]
            );
        }
        let request = hover_request_utf16(&workspace, &id, offset).unwrap();
        if name == "past EOF" {
            assert_eq!(row["upstream"], "invalid offset");
            assert!(request.is_none());
            continue;
        }
        let request = request.unwrap();
        assert_eq!(request.source_offset(), offset, "{name}");
        assert_eq!(request.method(), row["request"]["method"], "{name}");
        assert_eq!(request.capability(), "hoverProvider", "{name}");
        assert_eq!(
            json!(request.version()),
            row["request"]["version"],
            "{name}"
        );
        assert_eq!(request.params(), row["request"]["params"], "{name}");

        for step in row["after"].as_array().unwrap() {
            if step["sync"] == true {
                assert_eq!(workspace.sync(SyncKind::Incremental).unwrap().len(), 1);
            } else {
                let target = if step["other"] == true { &other } else { &id };
                record(&mut workspace, target, step);
            }
        }
        let file = workspace.file(&id).unwrap();
        assert_eq!(json!(file.version()), row["current"], "{name}");
        assert_eq!(json!(file.has_pending_changes()), row["pending"], "{name}");
        let payload = &row["reply"];
        let expected = (!payload.is_null()).then(|| Utf16ServerHover {
            range: (!payload["range"].is_null()).then(|| (&payload["range"]).try_into().unwrap()),
            contents: payload["contents"]
                .as_array()
                .unwrap()
                .iter()
                .map(documentation)
                .collect(),
        });
        let reply = Utf16ServerHover::from_json(row["replyJSON"].as_str().unwrap()).unwrap();
        assert_eq!(reply, expected, "{name}");
        let result = request.resolve(&workspace, reply.clone());
        assert_eq!(
            request.resolve_from_json(&workspace, row["replyJSON"].as_str().unwrap()),
            result,
            "{name}"
        );
        let stale = FeatureError::StaleResponse {
            uri: uri.into(),
            requested: request.version(),
            current: Some(file.version()),
        };
        match name {
            "pending source edit" | "synced source edit" => {
                assert_eq!(row["upstream"], json!([2, 3])); // Raw source reads the live draft.
                assert_eq!(result, Err(stale), "{name}");
            }
            "pending source edit without range" => {
                assert_eq!(row["upstream"], json!([2, 2]));
                assert_eq!(result, Err(stale));
            }
            "pending edit cancels out" => {
                assert_eq!(row["upstream"], json!([2, 9]));
                assert_eq!(file.draft(), &doc);
                assert_eq!(result, Err(stale));
                let fresh = hover_request_utf16(&workspace, &id, offset)
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    fresh.resolve(&workspace, reply).unwrap().unwrap().range,
                    Some(2..9)
                );
            }
            "column spills into another line" | "missing line" => {
                assert_eq!(
                    row["upstream"],
                    if name == "missing line" {
                        json!("invalid range")
                    } else {
                        json!([0, 8])
                    }
                );
                let end = reply.unwrap().range.unwrap().end;
                assert_eq!(result, Err(LspError::InvalidPosition(end).into()), "{name}");
            }
            "reversed range" => {
                assert_eq!(row["upstream"], json!([8, 2]));
                assert_eq!(
                    result,
                    Err(LspError::ReversedRange(reply.unwrap().range.unwrap()).into())
                );
            }
            _ => {
                if let Some(reply) = reply {
                    let [start, end]: [usize; 2] =
                        serde_json::from_value(row["upstream"].clone()).unwrap();
                    let mapped_range = reply.range.map(|_| start..end);
                    if mapped_range.is_none() {
                        assert_eq!([start, end], [offset, offset]); // Upstream anchors absent ranges.
                    }
                    let hover = result.unwrap().expect("accepted hover");
                    assert_eq!(hover.range, mapped_range, "{name}");
                    assert_eq!(hover.contents, reply.contents, "{name}");
                    let tooltip = hover.tooltip();
                    assert_eq!(
                        (tooltip.pos, tooltip.end, tooltip.above),
                        (start, Some(end), true),
                        "{name}"
                    );
                } else {
                    assert!(row["upstream"].is_null());
                    assert_eq!(result, Ok(None), "{name}");
                }
            }
        }
    }
}

#[test]
fn timed_lsp_hover_runs_through_lossless_view_and_hides_on_accepted_edits() {
    let source = hover_tooltips_utf16(Duration::from_millis(12));
    let doc = Text::from_lines(&[&[0xd83d, 0xde00, 0xd800]]).unwrap();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        source.extension(),
    )
    .unwrap();
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace
        .open_file("file:///hover", "plaintext", doc)
        .unwrap();
    let mut session = HoverSession::default();
    let now = Instant::now();
    let hit = Some(HoverTarget {
        pos: 1,
        side: HoverSide::After,
    });
    session.pointer_move(
        &state,
        now,
        HoverPointer {
            position: Some(1),
            range_position: Some(1),
            over_tooltip: None,
        },
        |_| panic!("cannot dismiss without an active hover"),
    );
    assert!(
        session
            .poll(&state, now + Duration::from_millis(11), hit)
            .is_none()
    );
    let at = now + Duration::from_millis(12);
    let pending = session.poll(&state, at, hit).unwrap();
    assert_eq!(pending.source, source.id());
    let exchange = hover_exchange_utf16(&workspace, &id, &state, &mut session, &source, pending)
        .unwrap()
        .unwrap();
    assert_eq!(exchange.request().source_offset(), 1);
    let publication = exchange
        .resolve_from_json(
            &workspace,
            &state,
            &mut session,
            r#"{"contents":"\ud800<>&"}"#,
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        publication.hover.contents,
        [Utf16Documentation::Markdown(vec![0xd800, 60, 62, 38])]
    );
    let selection_state = state
        .update(
            &ChangeSet::of(state.text().len(), []).unwrap(),
            Some(EditorSelection::single(2, 2)),
        )
        .unwrap()
        .state;
    assert!(publication.prepare(&selection_state).unwrap().is_none());
    let section = publication.tooltip.clone();
    state = publication
        .prepare(&state)
        .unwrap()
        .unwrap()
        .apply()
        .unwrap()
        .state;
    session.view_updated(&state, at);
    let empty = ChangeSet::of(state.text().len(), []).unwrap();
    state = state
        .update(&empty, Some(EditorSelection::single(2, 2)))
        .unwrap()
        .state;
    session.view_updated(&state, at);
    assert_eq!(source.active(&state).unwrap().tooltips(), &[section]);
    let edit = ChangeSet::of(state.text().len(), [Change::new(2..3, Text::default())]).unwrap();
    state = state.update(&edit, None).unwrap().state;
    session.view_updated(&state, at);
    assert!(!has_hover_tooltips(&state));
}

#[test]
fn exchanges_keep_unsynced_calls_and_ignore_stale_tokens_before_decoding() {
    let source = hover_tooltips_utf16(Duration::from_millis(12));
    let doc = Text::from_lines(&[&[0xd83d, 0xde00]]).unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        source.extension(),
    )
    .unwrap();
    let uri = "file:///hover-exchange";
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace.open_file(uri, "plaintext", doc.clone()).unwrap();
    let changes = ChangeSet::of(
        doc.len(),
        [Change::new(0..0, Text::from_lines(&[&[0xd800]]).unwrap())],
    )
    .unwrap();
    let draft = state.update(&changes, None).unwrap().state;
    workspace.record_change(&id, &doc, &changes).unwrap();
    let mut session = HoverSession::default();
    let target = HoverTarget {
        pos: 2,
        side: HoverSide::After,
    };
    let first = session.activate_hover(&draft, target, Some(&source), None)[0];
    assert!(
        hover_exchange_utf16(&workspace, &id, &state, &mut session, &source, first)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        hover_exchange_utf16(&workspace, &id, &draft, &mut session, &source, first).unwrap_err(),
        FeatureError::UnsyncedDocument(uri.into())
    );
    workspace.sync(SyncKind::Full).unwrap();
    let mut foreign = HoverSession::default();
    foreign.activate_hover(&draft, target, Some(&source), None);
    assert!(
        hover_exchange_utf16(&workspace, &id, &draft, &mut foreign, &source, first)
            .unwrap()
            .is_none()
    );
    let exchange = hover_exchange_utf16(&workspace, &id, &draft, &mut session, &source, first)
        .unwrap()
        .unwrap();
    assert_eq!(
        exchange.request().params()["position"],
        json!({"line":0,"character":2})
    );
    assert!(
        exchange
            .resolve_from_json(&workspace, &draft, &mut foreign, "invalid reply")
            .unwrap()
            .is_none()
    );
    assert!(session.is_deferred(&draft, first));

    let second = session.activate_hover(&draft, target, Some(&source), None)[0];
    let exchange = hover_exchange_utf16(&workspace, &id, &draft, &mut session, &source, second)
        .unwrap()
        .unwrap();
    let after = draft
        .update(
            &ChangeSet::of(draft.text().len(), []).unwrap(),
            Some(EditorSelection::single(1, 1)),
        )
        .unwrap()
        .state;
    session.view_updated(&after, Instant::now());
    assert!(
        exchange
            .resolve_from_json(&workspace, &after, &mut session, "invalid reply")
            .unwrap()
            .is_none()
    );
    assert!(!session.is_deferred(&after, second));
}

#[test]
fn hover_wire_refuses_invalid_documentation_and_shapes() {
    for (json, invalid) in [
        (r#"{"contents":null}"#, "Hover.contents"),
        (
            r#"{"contents":["\ud800",{"kind":"html","value":"x"}]}"#,
            "MarkupContent.kind",
        ),
        (r#"{"contents":{"value":"x"}}"#, "MarkedString"),
        (r#"{"contents":{"language":1,"value":"x"}}"#, "MarkedString"),
        (r#"{"contents":[],"range":false}"#, "Range"),
        (r#"{"contents":"\u00zz"}"#, "Hover"),
        ("null []", "Hover"),
    ] {
        assert_eq!(
            Utf16ServerHover::from_json(json),
            Err(LspError::InvalidFormat(invalid)),
            "{json}"
        );
    }
    assert_eq!(Utf16ServerHover::from_json("null"), Ok(None));
}

#[test]
fn only_accepted_nonempty_source_changes_invalidate_an_open_lifetime() {
    let uri = "file:///memory/same";
    let doc = Text::from_lines(&[&[0xd800, 0, 0xdc00]]).unwrap();
    let mut workspace = Utf16DocumentWorkspace::default();
    let mut other = Utf16DocumentWorkspace::default();
    let (id, _) = workspace.open_file(uri, "plaintext", doc.clone()).unwrap();
    let (foreign, _) = other.open_file(uri, "plaintext", doc.clone()).unwrap();
    let req = hover_request_utf16(&workspace, &id, 1).unwrap().unwrap();
    let reply = || {
        Some(Utf16ServerHover {
            range: None,
            contents: vec![Utf16Documentation::PlainText(vec![0xd800, 0, 0xdc00])],
        })
    };
    let stale = |current| FeatureError::StaleResponse {
        uri: uri.into(),
        requested: 0,
        current,
    };
    assert_eq!(
        hover_request_utf16(&workspace, &foreign, 1).unwrap_err(),
        LspError::MissingDocument(uri.into()).into()
    );
    assert_eq!(req.resolve(&other, reply()), Err(stale(None)));

    let unchanged = ChangeSet::of(doc.len(), []).unwrap();
    assert_eq!(
        workspace.record_change(&id, &Text::default(), &unchanged),
        Err(LspError::InvalidChangeSet)
    );
    workspace.record_change(&id, &doc, &unchanged).unwrap();
    assert!(req.resolve(&workspace, reply()).unwrap().is_some());

    let equal_text = ChangeSet::of(doc.len(), [Change::new(0..doc.len(), doc.clone())]).unwrap();
    workspace.record_change(&id, &doc, &equal_text).unwrap();
    assert_eq!(workspace.file(&id).unwrap().draft(), &doc);
    assert_eq!(req.resolve(&workspace, reply()), Err(stale(Some(0))));
    assert!(workspace.sync(SyncKind::None).unwrap().is_empty());
    assert_eq!(req.resolve(&workspace, reply()), Err(stale(Some(1))));

    let req = hover_request_utf16(&workspace, &id, 1).unwrap().unwrap();
    let at = |character| Position { line: 0, character };
    let bad = Range {
        start: at(u32::MAX),
        end: at(u32::MAX),
    };
    let invalid = Utf16ServerHover {
        range: Some(bad),
        contents: vec![],
    };
    assert_eq!(
        req.resolve(&workspace, Some(invalid.clone())),
        Err(LspError::InvalidPosition(bad.start).into())
    );
    workspace.close_file(&id).unwrap();
    let stale = Err(FeatureError::StaleResponse {
        uri: uri.into(),
        requested: 1,
        current: None,
    });
    assert_eq!(req.resolve(&workspace, reply()), stale);
    assert_eq!(req.resolve(&workspace, None), Ok(None));
    let (reopened, _) = workspace.open_file(uri, "plaintext", doc).unwrap();
    assert_eq!(req.resolve(&workspace, Some(invalid)), stale); // Check lifetime before range.
    let fresh = hover_request_utf16(&workspace, &reopened, 1)
        .unwrap()
        .unwrap();
    assert_eq!(fresh.version(), 2);
    assert!(fresh.resolve(&workspace, reply()).unwrap().is_some());
}

fn record(workspace: &mut Utf16DocumentWorkspace, id: &Utf16DocumentId, step: &Value) {
    let start = workspace.file(id).unwrap().draft().clone();
    let edit = Change::new(
        index(&step["from"])..index(&step["to"]),
        text(&step["lines"]),
    );
    let changes = ChangeSet::of(start.len(), [edit]).unwrap();
    workspace.record_change(id, &start, &changes).unwrap();
}

fn index(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn text(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn documentation(value: &Value) -> Utf16Documentation {
    match value["kind"].as_str() {
        Some("plaintext") => Utf16Documentation::PlainText(units(&value["value"])),
        Some("markdown") => Utf16Documentation::Markdown(units(&value["value"])),
        None if !value["string"].is_null() => Utf16Documentation::Markdown(units(&value["string"])),
        None => Utf16Documentation::Code {
            language: units(&value["language"]),
            value: units(&value["value"]),
        },
        Some(kind) => panic!("unexpected documentation kind: {kind}"),
    }
}
