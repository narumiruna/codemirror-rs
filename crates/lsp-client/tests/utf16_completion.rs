use std::{
    ops::Range as UnitRange,
    sync::{Arc, LazyLock, Mutex},
};

use codemirror_autocomplete::{
    autocomplete::utf16::{PickedCompletion, apply_picked_completion, picked_completion},
    snippet::utf16::{
        has_next_snippet_field, has_previous_snippet_field, next_snippet_field,
        previous_snippet_field,
    },
};
use codemirror_lsp_client::{
    LspError, SyncKind, Utf16DocumentId, Utf16DocumentWorkspace, Utf16TextEdit,
    features::{
        FeatureError, InsertTextFormat, Utf16CompletionDocumentation, Utf16CompletionEdit,
        Utf16CompletionEditRange, Utf16CompletionTrigger, Utf16ServerCompletionItem,
        Utf16ServerCompletionList, completion_request_utf16, completion_valid_for_utf16,
    },
};
use codemirror_state::{
    AnnotationType, EditError, Transaction,
    utf16::{
        CandidateFilterResult, Change, ChangePermission, ChangeSet, EditorSelection, EditorState,
        Extension, PreparedTransaction, SelectionRange, StateConfig, Text, TextInput,
        TransactionExtension, TransactionPlan, TransactionSpec,
    },
};
use serde_json::{Value, json};

static EXTENDED: LazyLock<AnnotationType<bool>> = LazyLock::new(AnnotationType::new);

#[test]
fn stock_completion_presentation_preserves_exact_units() {
    let (uri, rows) = pinned_rows(include_str!("fixtures/utf16_completion_presentation.jsonl"));
    let rows: Vec<_> = rows.collect();
    let items: Vec<_> = rows.iter().map(|row| &row["item"]).collect();
    let wire = rows
        .iter()
        .map(|row| row["itemJSON"].as_str().unwrap())
        .collect::<Vec<_>>();
    let wire = Utf16ServerCompletionList::from_json(&format!("[{}]", wire.join(","))).unwrap();
    assert_eq!(wire, reply(&json!(items)));
    let doc = Text::from_units(&[120]).unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(1, 1),
        Extension::default(),
    )
    .unwrap();
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace.open_file(&uri, "plaintext", doc).unwrap();
    let result =
        completion_request_utf16(&workspace, &id, &state, 1, Utf16CompletionTrigger::Invoked)
            .unwrap()
            .unwrap()
            .resolve(&workspace, wire)
            .unwrap()
            .unwrap();
    assert_eq!(result.items().len(), 30);
    for (index, (option, row)) in result.items().iter().zip(rows).enumerate() {
        let expected = &row["option"];
        assert_eq!(
            json!({"label": option.filter_label, "display": option.display_label,
            "detail": option.detail, "sort": option.sort_text, "type": option.option_kind(),
            "info": option.documentation.is_some()}),
            *expected,
            "option {index}"
        );
        assert_eq!(
            option.documentation,
            documentation(&row["documentInput"]),
            "info {index}"
        );
        let picked = result
            .prepare_insert(&workspace, &state, index)
            .unwrap()
            .unwrap();
        let annotation = picked.plan().annotation(picked_completion()).unwrap();
        assert_eq!(annotation.label, option.filter_label);
        assert_eq!(
            annotation.display_label.as_deref(),
            Some(option.display_label.as_slice())
        );
        assert_eq!(
            annotation
                .kind
                .as_ref()
                .map(|units| String::from_utf16(units).unwrap())
                .as_deref(),
            option.option_kind()
        );
        assert_eq!(annotation.detail, option.detail);
        assert_eq!(annotation.sort_text, option.sort_text);
        if index == 1 {
            assert!(annotation.snippet.is_some());
            assert_eq!(row["picked"], *expected);
        }
    }
}

#[test]
fn pinned_completion_source_and_picks() {
    let (uri, rows) = pinned_rows(include_str!("fixtures/utf16_completion.jsonl"));
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let doc = text(&row["lines"]);
        let point = number(&row["point"]);
        let selected_tail = row["selectTail"].as_u64();
        let mut config = StateConfig::new(&[], selected_tail.is_some());
        if let Some(separator) = row["separator"].as_str() {
            config = config.with_line_separator(&separator.encode_utf16().collect::<Vec<_>>());
        }
        if let Some(word) = row["word"].as_str() {
            let units: Arc<[u16]> = word.encode_utf16().collect();
            config = config.with_word_characters(move |_, _| Some(units.clone()));
        }
        let hooks = Arc::new(Mutex::new(Vec::new()));
        let snippet = &row["snippet"];
        if !snippet.is_null() {
            config = snippet_hooks(config, &row, &hooks);
        }
        let selection = if let Some(tail) = selected_tail {
            EditorSelection::new(
                vec![
                    SelectionRange::new(point + tail as usize, point),
                    SelectionRange::new(doc.len(), doc.len()),
                ],
                0,
            )
            .unwrap()
        } else {
            EditorSelection::single(point, point)
        };
        let mut state =
            EditorState::new_with_config(TextInput::Text(&doc), selection, config).unwrap();
        let mut workspace = Utf16DocumentWorkspace::default();
        let (id, _) = workspace.open_file(&uri, "plaintext", doc).unwrap();
        let trigger = match row["params"]["context"]["triggerKind"].as_u64().unwrap() {
            1 => Utf16CompletionTrigger::Invoked,
            2 => Utf16CompletionTrigger::Character(
                units(&row["params"]["context"]["triggerCharacter"])[0],
            ),
            kind => panic!("unexpected trigger kind: {kind}"),
        };
        let request = completion_request_utf16(&workspace, &id, &state, point, trigger)
            .unwrap()
            .unwrap();
        assert_eq!(request.method(), row["method"], "{name}");
        assert_eq!(request.capability(), "completionProvider", "{name}");
        assert_eq!(request.version(), 0, "{name}");
        assert_eq!(
            request.params_json(),
            row["paramsJSON"].as_str().unwrap(),
            "{name}"
        );
        let mut context = json!({"triggerKind": request.trigger().kind()});
        if let Utf16CompletionTrigger::Character(unit) = request.trigger() {
            context["triggerCharacter"] = json!([unit]);
        }
        let pos = request.position();
        assert_eq!(
            json!({"textDocument": {"uri": request.uri()}, "position": {"line": pos.line, "character": pos.character}, "context": context}),
            row["params"],
            "{name}"
        );

        if row["before"].is_array() {
            state = type_and_record(&mut workspace, &id, &state, &row["before"]);
            workspace.sync(SyncKind::Incremental).unwrap();
            assert_eq!(workspace.file(&id).unwrap().version(), 1);
        }
        let wire =
            Utf16ServerCompletionList::from_json(row["replyJSON"].as_str().unwrap()).unwrap();
        assert_eq!(wire, reply(&row["reply"]), "{name}");
        let result = request.resolve(&workspace, wire);
        if name == "null reply" {
            assert!(result.unwrap().is_none());
            continue;
        }
        if ["out of bounds range", "reversed range"].contains(&name) {
            assert_eq!(
                result.unwrap_err(),
                LspError::InvalidFormat("completion edit range").into(),
                "{name}"
            );
            continue;
        }
        let list = result.unwrap().unwrap();
        assert_eq!(
            list.range(&workspace).unwrap(),
            offsets(&row["resolvedRange"]),
            "{name}"
        );
        assert_eq!(
            list.is_incomplete,
            row["reply"]["isIncomplete"] == true,
            "{name}"
        );
        let options = row["options"].as_array().unwrap();
        assert_eq!(list.items().len(), options.len(), "{name}");
        for (item, expected) in list.items().iter().zip(options) {
            assert_eq!(item.display_label, units(&expected["display"]), "{name}");
            assert_eq!(item.filter_label, units(&expected["filter"]), "{name}");
            if expected["insert"].is_null() {
                assert_eq!(item.insert_text_format, InsertTextFormat::Snippet, "{name}");
            } else {
                assert_eq!(
                    item.insert_text_format,
                    InsertTextFormat::PlainText,
                    "{name}"
                );
                assert_eq!(item.insert_text, units(&expected["insert"]), "{name}");
            }
        }
        if row["after"].is_array() {
            state = type_and_record(&mut workspace, &id, &state, &row["after"]);
            assert!(workspace.file(&id).unwrap().has_pending_changes());
        }
        assert_eq!(
            list.range(&workspace).unwrap(),
            offsets(&row["mappedRange"]),
            "{name}"
        );
        if let Some(separator) = row["reconfigure"].as_str() {
            state = editor(
                state.text(),
                state.selection().main().head(),
                StateConfig::new(&[], false)
                    .with_line_separator(&separator.encode_utf16().collect::<Vec<_>>()),
            );
        }
        if !row["accepted"].is_null() || !snippet.is_null() {
            let pick = number(&row["pick"]);
            let prepared = if let Some(indent) = row["indent"].as_str() {
                let indent = indent.encode_utf16().collect::<Vec<_>>();
                list.prepare_insert_with_indent(&workspace, &state, pick, &indent)
            } else {
                list.prepare_insert(&workspace, &state, pick)
            }
            .unwrap()
            .unwrap();
            assert!(prepared.start().same_snapshot(&state), "{name}");
            let scroll = prepared.plan().scroll_into_view;
            if !snippet.is_null() {
                assert_eq!(prepared.plan().annotation(&EXTENDED), Some(&true), "{name}");
                let picked = prepared.plan().annotation(picked_completion()).unwrap();
                assert_eq!(metadata(picked), snippet["picked"], "{name}");
                assert_eq!(json!(*hooks.lock().unwrap()), snippet["hooks"], "{name}");
                let ranges: Vec<_> = prepared
                    .plan()
                    .changes
                    .desc()
                    .changed_ranges()
                    .map(|(old, _)| old)
                    .collect();
                if row["rejectPick"] == true {
                    assert!(ranges.is_empty(), "{name}");
                } else {
                    assert_eq!(ranges, [offsets(&row["replacement"])], "{name}");
                }
            }
            let accepted = prepared.plan().changes.clone();
            let transaction = prepared.apply().unwrap();
            if snippet.is_null() {
                assert_eq!(transaction.state.text(), &text(&row["accepted"]), "{name}");
                assert_eq!(
                    transaction.state.selection().main().head(),
                    number(&row["selection"]),
                    "{name}"
                );
            }
            assert!(transaction.is_user_event("input.complete"), "{name}");
            workspace
                .record_change(&id, state.text(), &accepted)
                .unwrap();
            assert_eq!(
                workspace.file(&id).unwrap().draft(),
                transaction.state.text(),
                "{name}"
            );
            if !snippet.is_null() {
                assert_eq!(
                    snapshot(&transaction.state, Some(scroll)),
                    snippet["accepted"],
                    "{name}"
                );
                check_navigation(transaction.state, &snippet["moves"], name);
            }
        }
    }
}

fn snippet_hooks(config: StateConfig, row: &Value, hooks: &Arc<Mutex<Vec<Value>>>) -> StateConfig {
    let expected = row["snippet"]["picked"].clone();
    let observe = {
        let hooks = hooks.clone();
        move |hook, candidate: &PreparedTransaction<'_>| -> Result<bool, EditError> {
            if !candidate.plan().is_user_event("input.complete") {
                return Ok(false);
            }
            assert_eq!(
                metadata(candidate.plan().annotation(picked_completion()).unwrap()),
                expected
            );
            hooks
                .lock()
                .unwrap()
                .push(json!([hook, candidate.new_doc()?.to_lines()]));
            Ok(true)
        }
    };
    let reject = row["rejectPick"] == true;
    let protect = row["protectTyping"] == true;
    config
        .with_candidate_change_filter({
            let observe = observe.clone();
            move |tr| {
                if observe("change", tr)? && reject {
                    Ok(ChangePermission::Reject)
                } else if protect && tr.plan().is_user_event("input.type") {
                    Ok(ChangePermission::Protect(std::iter::once(0..2).collect()))
                } else {
                    Ok(ChangePermission::Allow)
                }
            }
        })
        .with_candidate_filter({
            let observe = observe.clone();
            move |tr| {
                observe("filter", tr)?;
                Ok(CandidateFilterResult::Keep)
            }
        })
        .with_optional_candidate_extender(move |tr| {
            Ok(observe("extend", tr)?.then(|| TransactionExtension {
                annotations: vec![EXTENDED.of(true)],
                ..Default::default()
            }))
        })
}

fn metadata(item: &PickedCompletion) -> Value {
    assert!(item.snippet.is_some());
    json!({"filter": item.label, "display": item.display_label, "insert": item.insert})
}

fn snapshot(state: &EditorState, scroll: Option<bool>) -> Value {
    let selection = state.selection();
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|r| [r.anchor(), r.head()])
        .collect();
    json!({"lines": state.text().to_lines(), "selection": ranges, "main": selection.main_index(),
        "next": has_next_snippet_field(state).unwrap(), "prev": has_previous_snippet_field(state).unwrap(),
        "scroll": scroll})
}

fn check_navigation(mut state: EditorState, moves: &Value, name: &str) {
    for expected in moves.as_array().unwrap() {
        let action = expected["action"].as_str().unwrap();
        let plan = if action == "next" {
            next_snippet_field(&state)
        } else {
            previous_snippet_field(&state)
        }
        .unwrap();
        let scroll = plan.map(|plan| {
            assert!(plan.changes.is_empty(), "{name}");
            let scroll = plan.scroll_into_view;
            state = plan.apply(&state).unwrap().state;
            scroll
        });
        let mut actual = snapshot(&state, scroll);
        actual["action"] = json!(action);
        assert_eq!(actual, *expected, "{name}");
    }
}

#[test]
fn native_request_and_pick_guards() {
    let uri = "file:///guard";
    let mut workspace = Utf16DocumentWorkspace::default();
    let doc = Text::from_lines(&[&[b'a' as u16], &[0xd800]]).unwrap();
    let wrong_lines = Text::from_lines(&[doc.to_units().as_slice()]).unwrap();
    let config = StateConfig::new(&[], false);
    let state = editor(&doc, 1, config.clone());
    let wrong = editor(&wrong_lines, 1, config.clone());
    let readonly = editor(&doc, 1, config.with_read_only(true));
    let (id, _) = workspace.open_file(uri, "plaintext", doc.clone()).unwrap();
    let prepare = |workspace: &Utf16DocumentWorkspace, state: &EditorState, point| {
        completion_request_utf16(
            workspace,
            &id,
            state,
            point,
            Utf16CompletionTrigger::Invoked,
        )
    };
    assert!(prepare(&workspace, &state, doc.len()).unwrap().is_some());
    assert!(
        prepare(&workspace, &state, doc.len() + 1)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        prepare(&workspace, &wrong, 1).unwrap_err(),
        LspError::InvalidChangeSet.into()
    );
    let pending = prepare(&workspace, &state, 1).unwrap().unwrap();
    let list = prepare(&workspace, &state, 1)
        .unwrap()
        .unwrap()
        .resolve(
            &workspace,
            Some(Utf16ServerCompletionList {
                items: vec![
                    Utf16ServerCompletionItem {
                        label: vec![0xd801],
                        ..Default::default()
                    },
                    Utf16ServerCompletionItem {
                        additional_text_edits: Some(vec![]),
                        ..Default::default()
                    },
                    Utf16ServerCompletionItem {
                        insert_text_format: Some(InsertTextFormat::Snippet),
                        insert_text: Some("${1:x}$0".encode_utf16().collect()),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        list.prepare_insert(&workspace, &wrong, 0).unwrap_err(),
        LspError::InvalidChangeSet.into()
    );
    assert!(
        list.prepare_insert(&workspace, &readonly, 0)
            .unwrap()
            .is_none()
    );
    assert!(
        list.prepare_insert(&workspace, &readonly, 1)
            .unwrap()
            .is_none()
    );
    assert!(
        list.prepare_insert(&workspace, &readonly, 2)
            .unwrap()
            .is_none()
    );

    let foreign = Utf16DocumentWorkspace::default();
    assert!(matches!(
        list.range(&foreign),
        Err(FeatureError::StaleResponse { current: None, .. })
    ));
    let _ = type_and_record(
        &mut workspace,
        &id,
        &state,
        &json!([{ "from": 1, "insert": "x" }]),
    );
    assert_eq!(
        prepare(&workspace, &state, 1).unwrap_err(),
        FeatureError::UnsyncedDocument(uri.into())
    );
    assert_eq!(
        list.prepare_insert(&workspace, &state, 0).unwrap_err(),
        LspError::InvalidChangeSet.into()
    );
    workspace.close_file(&id).unwrap();
    workspace.open_file(uri, "plaintext", doc).unwrap();
    let stale = FeatureError::StaleResponse {
        uri: uri.into(),
        requested: 0,
        current: Some(1),
    };
    assert_eq!(list.range(&workspace), Err(stale.clone()));
    assert_eq!(pending.resolve(&workspace, None).unwrap_err(), stale);
}

#[test]
fn pinned_plain_completion_side_edits() {
    replay_side_edits(false);
}

#[test]
fn mapped_source_callbacks_match_the_pinned_picks() {
    replay_side_edits(true);
}

fn replay_side_edits(source: bool) {
    let (uri, rows) = pinned_rows(include_str!("fixtures/utf16_completion_side_edits.jsonl"));
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let hooks = Arc::new(Mutex::new(Vec::new()));
        let observe = {
            let hooks = hooks.clone();
            move |hook, tr: &PreparedTransaction<'_>| -> Result<bool, EditError> {
                if !tr.plan().is_user_event("input.complete") {
                    return Ok(false);
                }
                hooks
                    .lock()
                    .unwrap()
                    .push(json!([hook, side_pick_snapshot(tr)?]));
                Ok(true)
            }
        };
        let permission = |key: &str| {
            let range = &row[key];
            if range.is_null() {
                ChangePermission::Allow
            } else {
                ChangePermission::Protect(std::iter::once(offsets(range)).collect())
            }
        };
        let typing = permission("protectTyping");
        let pick = permission("protectPick");
        let selection = row["selection"].as_array().unwrap();
        let config = StateConfig::new(&[], selection.len() > 1)
            .with_candidate_change_filter({
                let observe = observe.clone();
                move |tr| {
                    Ok(if observe("change", tr)? {
                        pick.clone()
                    } else {
                        typing.clone()
                    })
                }
            })
            .with_candidate_filter({
                let observe = observe.clone();
                move |tr| {
                    observe("filter", tr)?;
                    Ok(CandidateFilterResult::Keep)
                }
            })
            .with_optional_candidate_extender(move |tr| {
                Ok(observe("extend", tr)?.then(|| TransactionExtension {
                    annotations: vec![EXTENDED.of(true)],
                    ..Default::default()
                }))
            });
        let config_at = |key: &str| {
            let config = config.clone();
            match row[key].as_str() {
                Some(separator) => {
                    config.with_line_separator(&separator.encode_utf16().collect::<Vec<_>>())
                }
                None => config,
            }
        };
        let selection = EditorSelection::new(
            selection
                .iter()
                .map(|pair| SelectionRange::new(number(&pair[0]), number(&pair[1])))
                .collect(),
            0,
        )
        .unwrap();
        let doc = text(&row["lines"]);
        let mut state =
            EditorState::new_with_config(TextInput::Text(&doc), selection, config_at("separator"))
                .unwrap();
        let mut workspace = Utf16DocumentWorkspace::default();
        let (id, _) = workspace.open_file(&uri, "plaintext", doc).unwrap();
        let request = completion_request_utf16(
            &workspace,
            &id,
            &state,
            number(&row["point"]),
            Utf16CompletionTrigger::Invoked,
        )
        .unwrap()
        .unwrap();
        let mut replay = Vec::new();
        if let Some(edits) = row["before"].as_array() {
            state = record_side_pick_typing(&mut workspace, &id, &state, edits, &mut replay);
            workspace.sync(SyncKind::Incremental).unwrap();
        }
        let response = reply(&row["reply"]).unwrap();
        let item = row.get("pick").map_or(0, number);
        let reversed = response.items[item]
            .additional_text_edits
            .as_ref()
            .unwrap()
            .iter()
            .map(|edit| edit.range)
            .find(|range| {
                (range.start.line, range.start.character) > (range.end.line, range.end.character)
            });
        let list = request
            .resolve(&workspace, Some(response))
            .unwrap()
            .unwrap();
        assert_eq!(
            list.range(&workspace).unwrap(),
            offsets(&row["resolvedRange"]),
            "{name}"
        );
        if let Some(edits) = row["after"].as_array() {
            state = record_side_pick_typing(&mut workspace, &id, &state, edits, &mut replay);
            assert!(workspace.file(&id).unwrap().has_pending_changes());
        }
        if row["reconfigure"].is_string() {
            state = state
                .prepare_transaction(&[TransactionSpec {
                    effects: &[config_at("reconfigure").reconfigure()],
                    ..Default::default()
                }])
                .unwrap()
                .apply()
                .unwrap()
                .state;
        }
        assert_eq!(
            list.range(&workspace).unwrap(),
            offsets(&row["mappedRange"]),
            "{name}"
        );
        let prepared = if source {
            let range = list.range(&workspace).unwrap();
            let mut result = list.into_source_result();
            for change in replay.iter().filter(|change| !change.is_empty()) {
                let next = result.map.as_ref().unwrap()(&result, change).unwrap();
                for (old, new) in result.result.options.iter().zip(next.result.options.iter()) {
                    assert_eq!(
                        Arc::ptr_eq(old, new),
                        old.apply.is_none(),
                        "{name}: mapped apply identity"
                    );
                }
                result = next;
            }
            let picked = &result.result.options[item];
            assert!(picked.apply.is_some());
            let prepared = apply_picked_completion(&state, range, picked);
            if reversed.is_some() {
                assert_eq!(prepared.unwrap_err(), EditError::InvalidRange);
                assert!(hooks.lock().unwrap().is_empty());
                continue;
            }
            Ok(prepared.unwrap())
        } else {
            list.prepare_insert(&workspace, &state, item)
        };
        assert_eq!(workspace.file(&id).unwrap().draft(), state.text(), "{name}");
        if let Some(reversed) = reversed {
            // The native guard also rejects the reversed range that the pin's
            // touch check happens to discard before ChangeSet validates it.
            assert_eq!(
                prepared.unwrap_err(),
                LspError::ReversedRange(reversed).into(),
                "{name}"
            );
            assert!(hooks.lock().unwrap().is_empty(), "{name}");
            continue;
        }
        let prepared = prepared.unwrap().unwrap();
        assert!(prepared.start().same_snapshot(&state), "{name}");
        assert_eq!(
            side_pick_snapshot(&prepared).unwrap(),
            row["accepted"],
            "{name}"
        );
        assert_eq!(json!(*hooks.lock().unwrap()), row["hooks"], "{name}");
        assert_eq!(prepared.plan().annotation(&EXTENDED), Some(&true), "{name}");
        let accepted = prepared.plan().changes.clone();
        let transaction = prepared.apply().unwrap();
        workspace
            .record_change(&id, state.text(), &accepted)
            .unwrap();
        assert_eq!(
            workspace.file(&id).unwrap().draft(),
            transaction.state.text(),
            "{name}"
        );
    }
}

fn side_pick_snapshot(tr: &PreparedTransaction<'_>) -> Result<Value, EditError> {
    let plan = tr.plan();
    let selection = tr.new_selection()?;
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|r| [r.anchor(), r.head()])
        .collect();
    let changes: Vec<_> = plan
        .changes
        .iter_changes(true)
        .map(|(range, _, insert)| json!([range.start, range.end, insert.to_lines()]))
        .collect();
    Ok(
        json!({"lines": tr.new_doc()?.to_lines(), "changes": changes, "selection": ranges,
        "main": selection.main_index(), "picked": plan.annotation(picked_completion()).is_some(),
        "event": plan.annotation(Transaction::user_event_annotation()), "scroll": plan.scroll_into_view}),
    )
}

fn record_side_pick_typing(
    workspace: &mut Utf16DocumentWorkspace,
    id: &Utf16DocumentId,
    state: &EditorState,
    edits: &[Value],
    replay: &mut Vec<codemirror_state::utf16::ChangeDesc>,
) -> EditorState {
    let changes = edits.iter().map(|edit| {
        let from = number(&edit["from"]);
        let to = edit["to"].as_u64().map_or(from, |to| to as usize);
        let insert: Vec<u16> = edit["insert"].as_str().unwrap().encode_utf16().collect();
        Change::new(from..to, state.to_text(&insert).unwrap())
    });
    let changes = ChangeSet::of(state.text().len(), changes).unwrap();
    let prepared = state
        .prepare_transaction(&[TransactionSpec {
            user_event: Some("input.type"),
            ..TransactionPlan::new(changes).as_spec()
        }])
        .unwrap();
    let accepted = prepared.plan().changes.clone();
    replay.push(accepted.desc().clone());
    let transaction = prepared.apply().unwrap();
    workspace
        .record_change(id, state.text(), &accepted)
        .unwrap();
    transaction.state
}

const RULES: &str = include_str!("fixtures/utf16_completion_rules.jsonl");

#[test]
fn pinned_completion_commit_keys() {
    let (uri, mut rows) = pinned_rows(RULES);
    let fixture = rows.find(|row| row["kind"] == "commitReply").unwrap();
    let doc = Text::from_units(&utf16("x")).unwrap();
    let state = editor(&doc, 1, StateConfig::default());
    let readonly = editor(&doc, 1, StateConfig::default().with_read_only(true));
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace.open_file(&uri, "plaintext", doc).unwrap();
    let request = || {
        completion_request_utf16(&workspace, &id, &state, 1, Utf16CompletionTrigger::Invoked)
            .unwrap()
            .unwrap()
    };
    let list = request()
        .resolve(&workspace, reply(&fixture["reply"]))
        .unwrap()
        .unwrap();
    assert_eq!(json!(list.commit_characters), fixture["defaults"]);
    assert_eq!(
        json!(
            list.items()
                .iter()
                .map(|item| &item.commit_characters)
                .collect::<Vec<_>>()
        ),
        fixture["overrides"]
    );
    assert_eq!(list.valid_for(&state, 0..1), Ok(None));
    assert_eq!(
        list.matches_commit_key(5, &[46]),
        Err(LspError::InvalidFormat("completion item index").into())
    );

    for row in rows.filter(|row| row["kind"] == "commit") {
        // A host, not this LSP helper, checks selection, popup and modifiers.
        if row["index"] == -1
            || row["flags"]["disabled"] == true
            || row["modifiers"]["metaKey"] == true
            || row["modifiers"]["ctrlKey"] == true
        {
            continue;
        }
        let index = number(&row["index"]);
        let matched = list.matches_commit_key(index, &units(&row["key"])).unwrap();
        assert_eq!(matched, !row["doc"].is_null(), "{row}");
        if !matched {
            continue;
        }
        if row["flags"]["readOnly"] == true {
            // The pin's keydown calls apply even when read-only. Native picks
            // keep the read-only guard, including on the snippet and side paths.
            assert!(
                list.prepare_insert(&workspace, &readonly, index)
                    .unwrap()
                    .is_none()
            );
            continue;
        }
        let pick = list
            .prepare_insert(&workspace, &state, index)
            .unwrap()
            .unwrap();
        let annotation = pick.plan().annotation(picked_completion());
        assert_eq!(annotation.is_some(), row["picked"] == true, "{row}");
        assert_eq!(
            json!(annotation.and_then(|item| item.commit_characters.as_ref())),
            row["pickedKeys"],
            "{row}"
        );
        assert_eq!(
            pick.new_doc().unwrap().to_units(),
            utf16(row["doc"].as_str().unwrap()),
            "{row}"
        );
    }
    let ordinary_pick = list.prepare_insert(&workspace, &state, 2).unwrap().unwrap();
    assert_eq!(
        ordinary_pick
            .plan()
            .annotation(picked_completion())
            .unwrap()
            .commit_characters,
        Some(vec![])
    );
    let array_list = request()
        .resolve(
            &workspace,
            reply(&json!([
                {"label": utf16("x"), "commitCharacters": [[46]]}, {"label": utf16("y")}
            ])),
        )
        .unwrap()
        .unwrap();
    assert_eq!(array_list.commit_characters, None);
    assert_eq!(array_list.matches_commit_key(0, &[46]), Ok(true));
    assert_eq!(array_list.matches_commit_key(1, &[46]), Ok(false));
    let empty_default = request()
        .resolve(
            &workspace,
            reply(&json!({"isIncomplete": false,
                "itemDefaults": {"commitCharacters": []}, "items": [{"label": utf16("x")}]
            })),
        )
        .unwrap()
        .unwrap();
    assert_eq!(empty_default.commit_characters, Some(vec![]));
    assert_eq!(empty_default.matches_commit_key(0, &[46]), Ok(false));
}

#[test]
fn pinned_default_completion_validity() {
    let (uri, mut rows) = pinned_rows(RULES);
    let fixture = rows.find(|row| row["kind"] == "validityReply").unwrap();
    let doc = Text::from_units(&utf16("x")).unwrap();
    let state = editor(&doc, 1, StateConfig::default());
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace.open_file(&uri, "plaintext", doc).unwrap();
    let request = || {
        completion_request_utf16(&workspace, &id, &state, 1, Utf16CompletionTrigger::Invoked)
            .unwrap()
            .unwrap()
    };
    let list = request()
        .resolve(&workspace, reply(&fixture["reply"]))
        .unwrap()
        .unwrap();
    for row in rows.filter(|row| row["kind"] == "validFor") {
        let value = units(&row["text"]);
        let padded = [utf16("#"), value.clone(), utf16("#")].concat();
        let doc = Text::from_lines(&[&padded]).unwrap();
        let state = editor(&doc, 0, StateConfig::default());
        assert_eq!(
            list.valid_for(&state, 1..1 + value.len()),
            Ok(row["valid"].as_bool()),
            "{row}"
        );
    }
    let empty = request()
        .resolve(&workspace, reply(&json!([])))
        .unwrap()
        .unwrap();
    assert_eq!(empty.valid_for(&state, 0..0), Ok(Some(true)));
    assert_eq!(empty.valid_for(&state, 0..1), Ok(Some(true)));
    assert_eq!(
        empty.valid_for(&state, 0..2),
        Err(LspError::InvalidChangeSet.into())
    );
}

#[test]
fn configured_completion_validity_captures_rule_but_uses_current_slice() {
    let doc = Text::from_lines(&[&utf16("|"), &utf16("a")]).unwrap();
    let config = StateConfig::new(&utf16("::"), false);
    let extensions = Extension::group([
        config.into(),
        completion_valid_for_utf16(|text, range, state| {
            range == (0..3) && state.selection().main().head() == 3 && text == utf16("|::a")
        }),
        completion_valid_for_utf16(|_, _, _| true),
    ]);
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(3, 3),
        extensions,
    )
    .unwrap();
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace
        .open_file("file:///configured", "plaintext", doc)
        .unwrap();
    let request = || {
        completion_request_utf16(&workspace, &id, &state, 3, Utf16CompletionTrigger::Invoked)
            .unwrap()
            .unwrap()
    };
    let pending = request();
    let next = state
        .prepare_transaction(&[TransactionSpec {
            effects: &[Extension::group([
                StateConfig::new(&utf16("--"), false).into(),
                completion_valid_for_utf16(|_, _, _| true),
            ])
            .reconfigure()],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    let list = pending
        .resolve(&workspace, reply(&json!([{"label": utf16("word")}])))
        .unwrap()
        .unwrap();
    assert_eq!(list.valid_for(&state, 0..3), Ok(Some(true)));
    assert_eq!(list.valid_for(&next, 0..3), Ok(Some(false)));
    assert_eq!(list.valid_for(&state, 2..3), Ok(Some(false)));
    let incomplete = request()
        .resolve(
            &workspace,
            reply(&json!({"items": [{"label": utf16("word")}], "isIncomplete": true})),
        )
        .unwrap()
        .unwrap();
    assert_eq!(incomplete.valid_for(&state, 0..3), Ok(None));
}

#[test]
fn completion_validity_after_accepted_typing_and_backspace() {
    let (uri, rows) = pinned_rows(RULES);
    let doc = Text::from_units(&utf16("::a")).unwrap();
    let mut state = editor(&doc, 3, StateConfig::default());
    let mut workspace = Utf16DocumentWorkspace::default();
    let (id, _) = workspace.open_file(&uri, "plaintext", doc).unwrap();
    let list = completion_request_utf16(&workspace, &id, &state, 3, Utf16CompletionTrigger::Invoked).unwrap().unwrap()
        .resolve(&workspace, reply(&json!({"items": [{"label": utf16("::answer")}], "isIncomplete": false,
            "itemDefaults": {"editRange": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}}}
        }))).unwrap().unwrap();
    let edits = [(3..3, "n"), (3..4, ""), (3..3, "!")];
    for ((range, insert), row) in edits
        .into_iter()
        .zip(rows.filter(|row| row["kind"] == "mappedValidity"))
    {
        let caret = range.start + insert.len();
        let changes = ChangeSet::of(
            state.text().len(),
            [Change::new(
                range,
                Text::from_units(&utf16(insert)).unwrap(),
            )],
        )
        .unwrap();
        let mut plan = TransactionPlan::new(changes);
        plan.selection = Some(EditorSelection::single(caret, caret));
        let prepared = state
            .prepare_transaction(&[TransactionSpec {
                user_event: Some(if insert.is_empty() {
                    "delete.backward"
                } else {
                    "input.type"
                }),
                ..plan.as_spec()
            }])
            .unwrap();
        workspace
            .record_change(&id, state.text(), &prepared.plan().changes)
            .unwrap();
        state = prepared.apply().unwrap().state;
        assert_eq!(state.text().to_units(), units(&row["text"]));
        let mapped = list.range(&workspace).unwrap();
        let valid = row["valid"].as_bool().unwrap();
        if valid {
            assert_eq!(mapped, offsets(&row["range"]));
        }
        assert_eq!(list.valid_for(&state, mapped), Ok(Some(valid)));
    }
}

fn utf16(value: &str) -> Vec<u16> {
    value.encode_utf16().collect()
}

fn pinned_rows(fixture: &str) -> (String, impl Iterator<Item = Value> + '_) {
    let mut rows = fixture
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(
        header["package"],
        format!(
            "@codemirror/lsp-client@{}",
            pin["version"].as_str().unwrap()
        )
    );
    assert_eq!(header["integrity"], pin["integrity"]);
    if let Some(autocomplete) = header.get("autocomplete") {
        let pin = manifest["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["name"] == "@codemirror/autocomplete")
            .unwrap();
        assert_eq!(
            autocomplete,
            &format!(
                "@codemirror/autocomplete@{}",
                pin["version"].as_str().unwrap()
            )
        );
        assert_eq!(header["autocompleteIntegrity"], pin["integrity"]);
    }
    (header["uri"].as_str().unwrap().to_owned(), rows)
}

fn editor(doc: &Text, point: usize, config: StateConfig) -> EditorState {
    EditorState::new_with_config(
        TextInput::Text(doc),
        EditorSelection::single(point, point),
        config,
    )
    .unwrap()
}

fn type_and_record(
    workspace: &mut Utf16DocumentWorkspace,
    id: &Utf16DocumentId,
    state: &EditorState,
    edits: &Value,
) -> EditorState {
    let mut caret = state.selection().main().head();
    let changes = edits.as_array().unwrap().iter().map(|edit| {
        let from = number(&edit["from"]);
        let text = state
            .to_text(
                &edit["insert"]
                    .as_str()
                    .unwrap()
                    .encode_utf16()
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        caret += text.len();
        Change::new(from..from, text)
    });
    let changes = ChangeSet::of(state.text().len(), changes).unwrap();
    let mut plan = TransactionPlan::new(changes);
    plan.selection = Some(EditorSelection::single(caret, caret));
    plan.annotations
        .push(Transaction::user_event_annotation().of("input.type".into()));
    let prepared = state.prepare_transaction(&[plan.as_spec()]).unwrap();
    let accepted = prepared.plan().changes.clone();
    let transaction = prepared.apply().unwrap();
    workspace
        .record_change(id, state.text(), &accepted)
        .unwrap();
    transaction.state
}

fn reply(value: &Value) -> Option<Utf16ServerCompletionList> {
    if value.is_null() {
        return None;
    }
    let items = if value.is_array() {
        value
    } else {
        &value["items"]
    };
    let defaults = &value["itemDefaults"];
    Some(Utf16ServerCompletionList {
        is_incomplete: value["isIncomplete"] == true,
        default_edit_range: defaults.get("editRange").map(edit_range),
        default_insert_text_format: format(&defaults["insertTextFormat"]),
        default_commit_characters: keys(defaults.get("commitCharacters")),
        items: items
            .as_array()
            .unwrap()
            .iter()
            .map(|item| Utf16ServerCompletionItem {
                label: units(&item["label"]),
                filter_text: item
                    .get("filterText")
                    .filter(|value| !value.is_null())
                    .map(units),
                sort_text: item
                    .get("sortText")
                    .filter(|value| !value.is_null())
                    .map(units),
                detail: item
                    .get("detail")
                    .filter(|value| !value.is_null())
                    .map(units),
                kind: item["kind"]
                    .as_u64()
                    .map(|kind| u32::try_from(kind).unwrap()),
                documentation: documentation(&item["documentation"]),
                insert_text: item
                    .get("insertText")
                    .filter(|value| !value.is_null())
                    .map(units),
                text_edit_text: item.get("textEditText").map(units),
                text_edit: item.get("textEdit").map(|edit| Utf16CompletionEdit {
                    range: edit_range(edit.get("range").unwrap_or(edit)),
                    new_text: units(&edit["newText"]),
                }),
                insert_text_format: format(&item["insertTextFormat"]),
                commit_characters: keys(item.get("commitCharacters")),
                additional_text_edits: item.get("additionalTextEdits").map(|edits| {
                    edits
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|edit| Utf16TextEdit {
                            range: (&edit["range"]).try_into().unwrap(),
                            new_text: units(&edit["newText"]),
                        })
                        .collect()
                }),
            })
            .collect(),
    })
}

fn documentation(value: &Value) -> Option<Utf16CompletionDocumentation> {
    let kind = value["kind"].as_str()?;
    let units = units(&value["value"]);
    Some(match kind {
        "string" => Utf16CompletionDocumentation::String(units),
        "plaintext" => Utf16CompletionDocumentation::PlainText(units),
        "markdown" => Utf16CompletionDocumentation::Markdown(units),
        _ => panic!("unexpected markup kind {kind}"),
    })
}

fn keys(value: Option<&Value>) -> Option<Vec<Vec<u16>>> {
    value
        .and_then(Value::as_array)
        .map(|keys| keys.iter().map(units).collect())
}

fn edit_range(value: &Value) -> Utf16CompletionEditRange {
    if let Some(insert) = value.get("insert") {
        Utf16CompletionEditRange::InsertReplace {
            insert: insert.try_into().unwrap(),
            replace: (&value["replace"]).try_into().unwrap(),
        }
    } else {
        Utf16CompletionEditRange::Single(value.try_into().unwrap())
    }
}

fn format(value: &Value) -> Option<InsertTextFormat> {
    value.as_u64().map(|kind| match kind {
        1 => InsertTextFormat::PlainText,
        2 => InsertTextFormat::Snippet,
        _ => panic!("unexpected completion format"),
    })
}

fn text(value: &Value) -> Text {
    let lines: Vec<_> = value.as_array().unwrap().iter().map(units).collect();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn number(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn offsets(value: &Value) -> UnitRange<usize> {
    number(&value[0])..number(&value[1])
}
