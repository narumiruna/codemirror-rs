use std::{collections::HashMap, time::Duration};

use codemirror_lsp_client::lsp::{
    LspError, Position, SyncKind, Utf16DocumentEvent, Utf16DocumentId, Utf16DocumentWorkspace,
    features::FeatureError,
    signature::{
        Utf16ServerSignatureHelp, Utf16SignatureDocumentation as Doc, Utf16SignatureEffect,
        Utf16SignatureInformation, Utf16SignatureParameter, Utf16SignatureParameterLabel,
        Utf16SignaturePlan, Utf16SignatureScheduler, Utf16SignatureTrigger as Trigger,
        signature_request_utf16,
    },
};
use codemirror_state::utf16::{
    Change, ChangePermission, ChangeSet, EditorSelection, EditorState, StateConfig, Text,
    TextInput, TransactionChanges, TransactionFilterResult, TransactionSpec,
};
use codemirror_view::view::utf16::{EditorView, TransactionStep, ViewUpdate};
use serde_json::{Value, json};

#[test]
fn stock_fake_peer_requests_display_and_lifetime() {
    let mut rows = include_str!("fixtures/utf16_signature.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .peekable();
    let header = rows.next().unwrap();
    assert_eq!(header["package"], "@codemirror/lsp-client@6.3.1");
    assert_eq!(
        header["integrity"],
        "sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw=="
    );
    let uri = header["uri"].as_str().unwrap();
    while let Some(start) = rows.next() {
        assert!(start["scenario"].is_string());
        let doc = text(array(&start["lines"]));
        let state = EditorState::new(doc.clone(), cursor(index(&start["caret"]))).unwrap();
        let mut view = EditorView::new(state);
        let mut workspace = Utf16DocumentWorkspace::default();
        let (id, open) = workspace.open_file(uri, "plaintext", doc).unwrap();
        let Utf16DocumentEvent::DidOpen { text, .. } = open else {
            panic!("expected didOpen")
        };
        assert_eq!(text, units(&start["openText"]));
        let triggers = array(&start["triggerCharacters"])
            .iter()
            .map(units)
            .collect::<Vec<_>>();
        let retriggers = array(&start["retriggerCharacters"])
            .iter()
            .map(units)
            .collect::<Vec<_>>();
        let mut shown: Option<Utf16SignaturePlan> = None;
        let mut pending = HashMap::new();
        while rows.peek().is_some_and(|row| row["scenario"].is_null()) {
            let row = rows.next().unwrap();
            let name = row["name"].as_str().unwrap();
            let update = row["update"]
                .as_array()
                .map(|steps| apply(&mut view, steps));
            if let Some(update) = &update {
                workspace.record_view_update(&id, update).unwrap();
            }
            let mut trigger = (row["invoke"] == true).then_some(Trigger::Invoked);
            if let Some(update) = &update {
                if update.doc_changed()
                    && array(&row["update"])
                        .iter()
                        .any(|step| step["type"] == true)
                {
                    let inserted = update
                        .changes()
                        .iter_changes(false)
                        .map(|(_, _, text)| text.to_units())
                        .collect::<Vec<_>>();
                    trigger = Trigger::automatic(
                        inserted.iter().map(Vec::as_slice),
                        shown.is_some(),
                        &triggers,
                        &retriggers,
                    );
                }
                if trigger.is_none()
                    && update.selection_set()
                    && shown.is_some()
                    && row["request"].is_string()
                {
                    // Simulate the host firing the debounce only for this action.
                    trigger = Some(Trigger::ContentChange);
                }
            }
            let events = if trigger.is_some() || row["sync"] == true {
                workspace.sync(SyncKind::Full).unwrap()
            } else {
                Vec::new()
            };
            assert_eq!(
                events.iter().map(pack_change).collect::<Vec<_>>(),
                array(&row["events"]),
                "{name}"
            );
            if let Some(trigger) = trigger {
                let offset = view.state().selection().main().head();
                let req = signature_request_utf16(&workspace, &id, offset, trigger, shown.as_ref())
                    .unwrap()
                    .expect(name);
                let sent = &row["sent"];
                assert_eq!(req.method(), sent["method"], "{name}");
                assert_eq!(req.capability(), "signatureHelpProvider");
                assert_eq!(
                    req.params_json(),
                    sent["paramsJSON"].as_str().unwrap(),
                    "{name}"
                );
                assert_eq!(req.uri(), sent["params"]["textDocument"]["uri"], "{name}");
                assert_eq!(req.version(), sent["version"], "{name}");
                assert_eq!(req.source_offset(), index(&sent["sourceOffset"]), "{name}");
                let Position { line, character } = req.position();
                assert_eq!(
                    json!({"line": line, "character": character}),
                    sent["params"]["position"],
                    "{name}"
                );
                let context = &sent["params"]["context"];
                assert_eq!(
                    req.context().trigger().kind(),
                    context["triggerKind"],
                    "{name}"
                );
                let character = match req.context().trigger() {
                    Trigger::Character(ch) => json!(ch),
                    _ => Value::Null,
                };
                assert_eq!(character, context["triggerCharacter"], "{name}");
                assert_eq!(
                    req.context().is_retrigger(),
                    context["isRetrigger"],
                    "{name}"
                );
                assert_eq!(
                    req.context().active_signature_help(),
                    help(&context["activeSignatureHelp"]).as_ref(),
                    "{name}"
                );
                assert!(
                    pending
                        .insert(row["request"].as_str().unwrap().to_owned(), req)
                        .is_none()
                );
            } else {
                assert!(row["sent"].is_null(), "{name}");
            }
            if let Some(reply_to) = row["respond"].as_str() {
                let req = pending.remove(reply_to).expect(name);
                let version = req.version();
                let raw = row["resultJSON"].as_str().unwrap();
                assert_eq!(
                    Utf16ServerSignatureHelp::from_json(raw).unwrap(),
                    help(&row["result"]),
                    "{name}"
                );
                let resolved = req.resolve_from_json(&workspace, raw, shown.as_ref());
                let effect = match resolved {
                    Err(FeatureError::StaleResponse { .. }) if row["stale"] == true => "keep",
                    Ok(effect) if row["stale"].is_null() => match effect {
                        Utf16SignatureEffect::Keep => "keep",
                        Utf16SignatureEffect::Clear => {
                            shown = None;
                            "clear"
                        }
                        Utf16SignatureEffect::Show(plan) => {
                            assert_eq!(plan.version(), version, "{name}");
                            shown = Some(plan);
                            "show"
                        }
                    },
                    other => panic!("unexpected response for {name}: {other:?}"),
                };
                assert_eq!(effect, row["expectedEffect"], "{name}");
            }
            if let Some(cycle) = row["cycle"].as_str() {
                let plan = shown.as_ref().expect(name);
                shown = Some(match cycle {
                    "next" => plan.next_signature(),
                    "prev" => plan.prev_signature(),
                    _ => panic!("unknown command: {cycle}"),
                });
            }
            assert_eq!(pack_plan(shown.as_ref(), &workspace), row["plan"], "{name}");
        }
        assert!(pending.is_empty());
    }
}

#[test]
fn invalid_preparations_do_not_supersede_and_lifetimes_do_not_alias() {
    let uri = "file:///signature";
    let doc = Text::from_lines(&[&[0xd83d, 0xde00, 0xd800]]).unwrap();
    let mut workspace = Utf16DocumentWorkspace::default();
    let mut foreign = Utf16DocumentWorkspace::default();
    let (id, _) = workspace.open_file(uri, "plaintext", doc.clone()).unwrap();
    let (other, _) = workspace
        .open_file("file:///other", "plaintext", doc.clone())
        .unwrap();
    let (foreign_id, _) = foreign.open_file(uri, "plaintext", doc.clone()).unwrap();
    let request =
        |ws: &Utf16DocumentWorkspace, id: &Utf16DocumentId, plan: Option<&Utf16SignaturePlan>| {
            signature_request_utf16(ws, id, 1, Trigger::Invoked, plan)
        };
    let pending = request(&workspace, &id, None).unwrap().unwrap();
    assert!(
        signature_request_utf16(&workspace, &id, doc.len() + 1, Trigger::Invoked, None)
            .unwrap()
            .is_none()
    );
    for trigger in [Trigger::Character(vec![]), Trigger::ContentChange] {
        assert_eq!(
            signature_request_utf16(&workspace, &id, 1, trigger, None).unwrap_err(),
            LspError::InvalidFormat("SignatureHelpContext").into()
        );
    }
    assert_eq!(
        request(&workspace, &foreign_id, None).unwrap_err(),
        LspError::MissingDocument(uri.into()).into()
    );
    let insert = ChangeSet::of(doc.len(), [Change::new(0..0, doc.clone())]).unwrap();
    assert_eq!(
        workspace.record_change(&id, &Text::default(), &insert),
        Err(LspError::InvalidChangeSet)
    );
    workspace.record_change(&other, &doc, &insert).unwrap();
    workspace.sync(SyncKind::Full).unwrap();
    let data = help(&json!({"signatures":[{"label":[0xd800]}],"activeSignature":7}));
    let Utf16SignatureEffect::Show(plan) = pending.resolve(&workspace, data, None).unwrap() else {
        panic!("no shown plan")
    };
    assert_eq!(plan.anchor(&workspace).unwrap(), 1);
    assert_eq!(plan.active_index(), 0); // Guard: out-of-range server index, not stock parity.
    assert!(matches!(
        plan.anchor(&foreign),
        Err(FeatureError::StaleResponse { current: None, .. })
    ));
    assert!(matches!(
        request(&workspace, &other, Some(&plan)),
        Err(FeatureError::StaleResponse { .. })
    ));

    let pending = request(&workspace, &id, Some(&plan)).unwrap().unwrap();
    workspace.record_change(&id, &doc, &insert).unwrap();
    assert_eq!(plan.anchor(&workspace).unwrap(), 4);
    assert_eq!(
        request(&workspace, &id, Some(&plan)).unwrap_err(),
        FeatureError::UnsyncedDocument(uri.into())
    );
    assert!(matches!(
        pending.resolve(&workspace, None, Some(&plan)),
        Ok(Utf16SignatureEffect::Clear)
    ));
    workspace.sync(SyncKind::Full).unwrap();
    let wrong_workspace = request(&workspace, &id, None).unwrap().unwrap();
    assert!(matches!(
        wrong_workspace.resolve(&foreign, None, None),
        Err(FeatureError::StaleResponse { current: None, .. })
    ));
    let pending = request(&workspace, &id, Some(&plan)).unwrap().unwrap();
    workspace.close_file(&id).unwrap();
    let (reopened, _) = workspace.open_file(uri, "plaintext", doc).unwrap();
    assert!(matches!(
        pending.resolve(&workspace, None, None),
        Err(FeatureError::StaleResponse { current: None, .. })
    ));
    assert!(matches!(
        request(&workspace, &reopened, Some(&plan)),
        Err(FeatureError::StaleResponse { current: None, .. })
    ));
    assert_eq!(
        request(&workspace, &reopened, None)
            .unwrap()
            .unwrap()
            .version(),
        2
    );
}

#[test]
fn malformed_spans_are_rejected_without_coercing_valid_zero_spans() {
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace
        .open_file("file:///signature", "plaintext", Text::default())
        .unwrap();
    let request = || {
        signature_request_utf16(&workspace, &id, 0, Trigger::Invoked, None)
            .unwrap()
            .unwrap()
    };
    let reply = |span| {
        help(&json!({"activeParameter":0,"signatures":[
            {"label":[55296],"parameters":[{"label":{"span":span}}]}
        ]}))
    };
    for span in [[1, 0], [0, 2]] {
        assert_eq!(
            request()
                .resolve(&workspace, reply(span), None)
                .unwrap_err(),
            LspError::InvalidFormat("ParameterInformation.label").into()
        );
    }
    let Utf16SignatureEffect::Show(plan) =
        request().resolve(&workspace, reply([0, 0]), None).unwrap()
    else {
        panic!("no shown plan")
    };
    assert_eq!(plan.parameter_span(), Some(0..0));
    assert_eq!(plan.highlight(), None);
}

#[test]
fn stock_signature_schedule_matches_accepted_updates_and_wire() {
    let mut rows = include_str!("fixtures/utf16_signature_schedule.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    assert_eq!(header["package"], "@codemirror/lsp-client@6.3.1");
    let provider = &header["capabilities"]["signatureHelpProvider"];
    let characters = |name: &str| {
        array(&provider[name])
            .iter()
            .map(|value| value.as_str().unwrap().encode_utf16().collect::<Vec<_>>())
            .collect::<Vec<_>>()
    };
    let triggers = characters("triggerCharacters");
    let retriggers = characters("retriggerCharacters");
    let open = rows.next().unwrap();
    let frame = &open["wire"][0];
    let source = units(&frame["text"]);
    let doc = Text::from_lines(&source.split(|unit| *unit == 10).collect::<Vec<_>>()).unwrap();
    let mut view = EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Text(&doc),
            cursor(index(&open["head"])),
            StateConfig::default()
                .with_change_filter(|_, plan| {
                    if plan.is_user_event("input.type.suppressed") {
                        ChangePermission::Reject
                    } else {
                        ChangePermission::Allow
                    }
                })
                .with_transaction_filter(|_, plan| {
                    Ok(if plan.is_user_event("input.type.rejected") {
                        TransactionFilterResult::Specs(Vec::new())
                    } else {
                        TransactionFilterResult::Transaction(plan)
                    })
                })
                .into(),
        )
        .unwrap(),
    );
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, notice) = workspace
        .open_file(frame["uri"].as_str().unwrap(), "plaintext", doc)
        .unwrap();
    let Utf16DocumentEvent::DidOpen { version, text, .. } = notice else {
        panic!("expected open")
    };
    assert_eq!(json!(version), frame["version"]);
    assert_eq!(text, source);
    let mut scheduler = Utf16SignatureScheduler::new(id.clone());
    let mut shown = None;
    let mut pending = None;
    let mut requests = 0;
    for row in rows.take_while(|row| row["at"].is_number()) {
        let name = row["name"].as_str().unwrap();
        let now = Duration::from_millis(row["at"].as_u64().unwrap());
        let mut start = scheduler.poll(now, view.state());
        let input = &row["input"];
        if input["invoke"] == true {
            assert!(start.is_none(), "{name}");
            start = Some(scheduler.invoke(view.state(), shown.as_ref()));
        }
        if input["update"].is_object() {
            assert!(start.is_none(), "{name}");
            let update = apply(&mut view, std::slice::from_ref(&input["update"]));
            assert_eq!(
                json!({"docChanged":update.doc_changed(),"selectionSet":update.selection_set()}),
                row["effective"],
                "{name}"
            );
            workspace.record_view_update(&id, &update).unwrap();
            start = scheduler.update(now, &update, shown.as_ref(), &triggers, &retriggers);
        }
        let mut frames = Vec::new();
        if let Some(start) = start {
            for event in workspace.sync(SyncKind::Full).unwrap() {
                let Utf16DocumentEvent::DidChange {
                    uri,
                    version,
                    content_changes,
                } = event
                else {
                    panic!("expected change")
                };
                let [change] = content_changes.as_slice() else {
                    panic!("expected full sync")
                };
                assert!(change.range.is_none());
                frames.push(json!({"method":"textDocument/didChange","uri":uri,"version":version,"text":change.text}));
            }
            let request = start.prepare(&workspace).unwrap().expect(name);
            frames.push(json!({"method":request.method(),"paramsJSON":request.params_json()}));
            assert!(pending.replace(request).is_none(), "{name}");
            requests += 1;
        }
        if let Some(raw) = input["replyJSON"].as_str() {
            match pending
                .take()
                .expect(name)
                .resolve_from_json(&workspace, raw, shown.as_ref())
                .unwrap()
            {
                Utf16SignatureEffect::Keep => {}
                Utf16SignatureEffect::Clear => shown = None,
                Utf16SignatureEffect::Show(plan) => shown = Some(plan),
            }
        }
        assert_eq!(json!(frames), row["wire"], "{name}");
        assert_eq!(
            json!(view.state().selection().main().head()),
            row["head"],
            "{name}"
        );
        assert_eq!(
            json!(shown.as_ref().map(|plan| plan.anchor(&workspace).unwrap())),
            row["anchor"],
            "{name}"
        );
        let deadlines = scheduler
            .deadline()
            .into_iter()
            .map(|deadline| deadline.as_millis())
            .collect::<Vec<_>>();
        assert_eq!(json!(deadlines), row["due"], "{name}");
    }
    assert_eq!(requests, 5);
    assert!(pending.is_none());
}

#[test]
fn scheduled_starts_require_the_captured_draft_and_open_lifetime() {
    let uri = "file:///scheduled-signature";
    let doc = Text::from_lines(&[&[0xd83d, 0xde00], &[0xd800]]).unwrap();
    let mut view = EditorView::new(EditorState::new(doc.clone(), cursor(1)).unwrap());
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace.open_file(uri, "plaintext", doc.clone()).unwrap();
    let mut scheduler = Utf16SignatureScheduler::new(id.clone());
    let request = scheduler
        .invoke(view.state(), None)
        .prepare(&workspace)
        .unwrap()
        .unwrap();
    let Utf16SignatureEffect::Show(plan) = request
        .resolve_from_json(&workspace, r#"{"signatures":[{"label":"f\ud800"}]}"#, None)
        .unwrap()
    else {
        panic!("expected shown signature");
    };
    let selection = apply(&mut view, &[json!({"selection":1})]);
    workspace.record_view_update(&id, &selection).unwrap();
    assert!(
        scheduler
            .update(Duration::ZERO, &selection, None, &[], &[])
            .is_none()
    );
    assert_eq!(scheduler.deadline(), None);
    assert!(
        scheduler
            .update(Duration::ZERO, &selection, Some(&plan), &[], &[])
            .is_none()
    );
    assert_eq!(scheduler.deadline(), Some(Duration::from_millis(250)));
    scheduler.cancel();
    assert!(
        scheduler
            .poll(Duration::from_millis(250), view.state())
            .is_none()
    );

    let stale = scheduler.invoke(view.state(), Some(&plan));
    let insert = apply(&mut view, &[json!({"edits":[[0,0,[65]]]})]);
    workspace.record_view_update(&id, &insert).unwrap();
    assert!(stale.prepare(&workspace).unwrap().is_none());
    assert_eq!(
        scheduler
            .invoke(view.state(), Some(&plan))
            .prepare(&workspace)
            .unwrap_err(),
        FeatureError::UnsyncedDocument(uri.into()),
    );
    let detached = scheduler.invoke(view.state(), Some(&plan));
    workspace.close_file(&id).unwrap();
    workspace
        .open_file(uri, "plaintext", view.state().text().clone())
        .unwrap();
    assert_eq!(
        detached.prepare(&workspace).unwrap_err(),
        LspError::MissingDocument(uri.into()).into(),
    );
}

#[test]
fn scheduler_checks_the_composed_accepted_typing_not_each_intermediate_edit() {
    let uri = "file:///typing-signature";
    let doc = Text::from_lines(&[&[b'a'.into(), b'z'.into()]]).unwrap();
    let mut view = EditorView::new(EditorState::new(doc.clone(), cursor(0)).unwrap());
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace.open_file(uri, "plaintext", doc.clone()).unwrap();
    let mut scheduler = Utf16SignatureScheduler::new(id.clone());
    let trigger = [vec![40]];
    let retrigger = [vec![44]];
    let undo_in_batch = apply(
        &mut view,
        &[
            json!({"edits":[[1,1,[40]]],"type":true}),
            json!({"edits":[[1,2,[]]]}),
        ],
    );
    workspace.record_view_update(&id, &undo_in_batch).unwrap();
    assert!(
        scheduler
            .update(Duration::ZERO, &undo_in_batch, None, &trigger, &retrigger)
            .is_none()
    );
    let inactive = apply(&mut view, &[json!({"edits":[[1,1,[44]]],"type":true})]);
    workspace.record_view_update(&id, &inactive).unwrap();
    assert!(
        scheduler
            .update(Duration::ZERO, &inactive, None, &trigger, &retrigger)
            .is_none()
    );
    let typing = apply(
        &mut view,
        &[
            json!({"edits":[[0,0,[40]]],"type":true}),
            json!({"edits":[[4,4,[0xd800]]],"selection":5}),
        ],
    );
    workspace.record_view_update(&id, &typing).unwrap();
    let start = scheduler
        .update(
            Duration::ZERO,
            &typing,
            None,
            &[vec![40], vec![0xd800]],
            &retrigger,
        )
        .unwrap();
    workspace.sync(SyncKind::Full).unwrap();
    let request = start.prepare(&workspace).unwrap().unwrap();
    assert_eq!(request.source_offset(), 5);
    assert_eq!(
        request.context().trigger(),
        &Trigger::Character(vec![0xd800])
    );
}

fn apply(view: &mut EditorView, steps: &[Value]) -> ViewUpdate {
    let mut state = view.state().clone();
    let steps = steps
        .iter()
        .map(|step| {
            let edits = step["edits"].as_array().into_iter().flatten().map(|edit| {
                let edit = array(edit);
                Change::new(index(&edit[0])..index(&edit[1]), text(&edit[2..]))
            });
            let changes = ChangeSet::of(state.text().len(), edits).unwrap();
            let selection = step["selection"].as_u64().map(|n| cursor(n as usize));
            let spec = TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                selection: selection.as_ref(),
                user_event: step["userEvent"]
                    .as_str()
                    .or((step["type"] == true).then_some("input.type")),
                ..TransactionSpec::default()
            };
            let accepted =
                TransactionStep::apply(state.prepare_transaction(&[spec]).unwrap()).unwrap();
            state = accepted.transaction().state.clone();
            accepted
        })
        .collect::<Vec<_>>();
    view.update(steps).unwrap().unwrap()
}

fn pack_plan(plan: Option<&Utf16SignaturePlan>, workspace: &Utf16DocumentWorkspace) -> Value {
    let Some(plan) = plan else { return Value::Null };
    let tip = plan.tooltip(workspace).unwrap();
    let label = &plan.signature().label;
    let highlight = plan.highlight();
    json!({
        "anchor": tip.pos, "above": tip.above, "active": plan.active_index(), "count": plan.signatures().len(),
        "label": label, "highlight": highlight.clone().map(|span| [span.start, span.end]),
        "highlightedText": highlight.map(|span| &label[span]),
        "documentation": plan.documentation().map(|doc| match doc {
            Doc::String(text) => json!({"string":text}),
            Doc::PlainText(text) => json!({"kind":"plaintext","value":text}),
            Doc::Markdown(text) => json!({"kind":"markdown","value":text}),
        }),
    })
}

fn pack_change(event: &Utf16DocumentEvent) -> Value {
    let Utf16DocumentEvent::DidChange {
        uri,
        version,
        content_changes,
    } = event
    else {
        panic!("expected didChange")
    };
    let changes = content_changes
        .iter()
        .map(|change| {
            assert!(change.range.is_none());
            json!({"text": change.text})
        })
        .collect::<Vec<_>>();
    json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":version},"contentChanges":changes}})
}

fn help(value: &Value) -> Option<Utf16ServerSignatureHelp> {
    (!value.is_null()).then(|| Utf16ServerSignatureHelp {
        signatures: array(&value["signatures"])
            .iter()
            .map(|sig| Utf16SignatureInformation {
                label: units(&sig["label"]),
                documentation: docs(&sig["documentation"]),
                parameters: sig["parameters"].as_array().map(|params| {
                    params
                        .iter()
                        .map(|param| {
                            let label = &param["label"];
                            Utf16SignatureParameter {
                                label: if let Some(span) = label["span"].as_array() {
                                    Utf16SignatureParameterLabel::Offsets(
                                        index(&span[0])..index(&span[1]),
                                    )
                                } else {
                                    Utf16SignatureParameterLabel::String(units(&label["string"]))
                                },
                                documentation: docs(&param["documentation"]),
                            }
                        })
                        .collect()
                }),
                active_parameter: optional_index(&sig["activeParameter"]),
            })
            .collect(),
        active_signature: optional_index(&value["activeSignature"]),
        active_parameter: optional_index(&value["activeParameter"]),
    })
}

fn docs(value: &Value) -> Option<Doc> {
    if value.is_null() {
        return None;
    }
    Some(match value["kind"].as_str() {
        Some("plaintext") => Doc::PlainText(units(&value["value"])),
        Some("markdown") => Doc::Markdown(units(&value["value"])),
        None => Doc::String(units(&value["string"])),
        Some(kind) => panic!("unrecognized documentation kind {kind}"),
    })
}

fn cursor(offset: usize) -> EditorSelection {
    EditorSelection::single(offset, offset)
}

fn index(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn optional_index(value: &Value) -> Option<usize> {
    (!value.is_null()).then(|| index(value))
}

fn array(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn text(lines: &[Value]) -> Text {
    let lines = lines.iter().map(units).collect::<Vec<_>>();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}
