use super::*;
use codemirror_autocomplete::autocomplete::utf16::{self as ac, ViewCompletions};
use codemirror_lint::lint::utf16::batch::diagnostic_count;
use codemirror_lsp_client::{
    LanguageServerCommand as Cmd, LanguageServerExtensions, Utf16DocumentId,
    Utf16NotificationExtension, Utf16NotificationHandlers, WindowLogLevel,
    language_server_extensions,
    signature::SignatureCommand as Sig,
    utf16_session::{SessionCompletionSource, stock::*},
};
use codemirror_state::{Assoc, Precedence};
use codemirror_view::view::utf16::{
    keymap::{
        KeyBinding, KeyDispatcher, KeyEvent, KeyModifiers, KeyPlatform, keymap_input, keymap_inputs,
    },
    panels::get_dialog,
};
use std::cell::RefCell;

fn pin() -> Value {
    serde_json::from_str(include_str!("../fixtures/managed_stock.json")).unwrap()
}
fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn name(command: Cmd) -> &'static str {
    match command {
        Cmd::FormatDocument => "formatDocument",
        Cmd::RenameSymbol => "renameSymbol",
        Cmd::JumpToDefinition => "jumpToDefinition",
        Cmd::JumpToDeclaration => "jumpToDeclaration",
        Cmd::JumpToImplementation => "jumpToImplementation",
        Cmd::JumpToTypeDefinition => "jumpToTypeDefinition",
        Cmd::FindReferences => "findReferences",
        Cmd::CloseReferencePanel => "closeReferencePanel",
        Cmd::Signature(Sig::Show) => "showSignatureHelp",
        Cmd::Signature(Sig::Next) => "nextSignature",
        Cmd::Signature(Sig::Previous) => "prevSignature",
    }
}
fn describe(bindings: &[KeyBinding<Cmd>]) -> Vec<Value> {
    bindings
        .iter()
        .map(|b| json!([b.key, name(b.run.unwrap()), b.prevent_default]))
        .collect()
}
fn groups(view: &EditorView) -> Vec<Value> {
    keymap_inputs(view.state())
        .unwrap()
        .iter()
        .flat_map(|g| {
            if g.is::<Vec<KeyBinding<()>>>() {
                vec![json!(["sentinel", "sentinel", false])]
            } else {
                g.downcast_ref::<Vec<KeyBinding<Cmd>>>()
                    .map_or_else(Vec::new, |b| describe(b))
            }
        })
        .collect()
}
fn stock_peer(legacy: bool) -> (Peer, Utf16DocumentId, StockEditor) {
    let bundle = if legacy {
        LanguageServerExtensions::legacy()
    } else {
        language_server_extensions()
    };
    let start = Instant::now();
    let clock = Arc::new(AtomicU64::new(0));
    let now = clock.clone();
    let mut session = Utf16Session::with_extensions(
        bundle,
        move || start + Duration::from_millis(now.load(Ordering::Relaxed)),
        3000,
    );
    let mut view = EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&units("abc d")),
            EditorSelection::single(1, 1),
            keymap_input(vec![KeyBinding::new("sentinel", ())]),
        )
        .unwrap(),
    );
    let stock = session.attach_stock(&mut view, A, "text").unwrap();
    let id = session.client().document_id(&view).unwrap();
    let mut host = Host::default();
    host.views.insert(A.into(), view);
    host.overlay_token = Some(7);
    let (epoch, initialize) = session
        .connect(codemirror_lsp_client::initialize_params(
            bundle.client_capabilities(),
            None,
            None,
            [],
        ))
        .unwrap();
    (
        Peer {
            session,
            host,
            clock,
            start,
            epoch,
            initialize,
        },
        id,
        stock,
    )
}
fn notify(p: &mut Peer, method: &str, params: &str) {
    let body = format!(r#"{{"jsonrpc":"2.0","method":"{method}","params":{params}}}"#);
    assert!(matches!(
        p.session
            .receive(p.epoch, body.as_bytes(), &mut p.host)
            .unwrap(),
        SessionDelivery::Notification { .. }
    ));
}

#[test]
fn audit_has_exactly_one_entry_per_pinned_runtime_export() {
    let entries: Vec<_> = include_str!("../fixtures/managed_stock.md")
        .lines()
        .filter_map(|line| {
            line.strip_prefix("| `")?
                .split_once("` |")
                .map(|(name, _)| name)
        })
        .collect();
    assert_eq!(entries.len(), 27);
    assert_eq!(json!(entries), pin()["exports"]);
}

#[test]
fn one_authoritative_view_matches_default_workspace_not_a_multi_writer_contract() {
    let (mut p, id, _stock) = stock_peer(false);
    let mut other = EditorView::new(
        EditorState::new(
            p.host.views[A].state().text().clone(),
            EditorSelection::single(0, 0),
        )
        .unwrap(),
    );
    let client = p.session.client();
    let duplicate = p.session.attach_stock(&mut other, A, "text").is_err();
    let original = p.host.request_file(A, client).unwrap();
    let displayed = p
        .host
        .display(A, client)
        .and_then(|v| client.document_id(v))
        .unwrap();
    assert_eq!(
        json!({
            "duplicateRejected":duplicate,
            "count":client.with_workspace(|ws|ws.files().len()),
            "original":original.same_lifetime(&id),
            "displayOriginal":displayed.same_lifetime(&id),
            "missingFile":p.host.request_file("memory:missing",client).is_none(),
            "missingDisplay":p.host.display("memory:missing",client).is_none(),
        }),
        pin()["workspace"]
    );
}

#[test]
fn installed_keys_and_diagnostics_match_both_pinned_compositions() {
    let pin = pin();
    for (name, actual) in [
        ("formatKeymap", describe(&format_keymap())),
        ("renameKeymap", describe(&rename_keymap())),
        (
            "jumpToDefinitionKeymap",
            describe(&jump_to_definition_keymap()),
        ),
        ("findReferencesKeymap", describe(&find_references_keymap())),
        ("signatureKeymap", describe(&signature_keymap())),
    ] {
        assert_eq!(json!(actual), pin["keymaps"][name]);
    }
    for legacy in [false, true] {
        let (mut p, _, _stock) = stock_peer(legacy);
        p.ready();
        let expected = &pin["bundles"][if legacy { "legacy" } else { "current" }];
        let caps: Value = serde_json::from_str(&p.initialize).unwrap();
        assert_eq!(
            caps["params"]["capabilities"]["textDocument"]
                .get("publishDiagnostics")
                .is_some(),
            expected["diagnosticCapability"]
        );
        assert_eq!(json!(groups(&p.host.views[A])), expected["keys"]);
        p.host.edit(A, 0, &[0xd800]);
        notify(
            &mut p,
            "textDocument/publishDiagnostics",
            r#"{"uri":"memory:a","diagnostics":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":2}},"message":"\udfff"}]}"#,
        );
        assert_eq!(
            diagnostic_count(p.host.views[A].state()).unwrap(),
            expected["diagnostics"].as_u64().unwrap() as usize
        );
        assert_eq!(p.deadline(), (!legacy).then_some(500));
    }
    let view = EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&[]),
            EditorSelection::single(0, 0),
            Extension::group([
                keymap_input(vec![KeyBinding::new("sentinel", ())]),
                signature_help(false),
            ]),
        )
        .unwrap(),
    );
    assert_eq!(json!(groups(&view)), pin["noSignatureKeys"]);
}

#[test]
fn key_dispatch_opens_refreshes_cancels_and_submits_the_checked_rename_dialog() {
    let (mut p, id, _stock) = stock_peer(false);
    p.ready();
    let class = units("cm-lsp-rename-panel");
    let mut keys = KeyDispatcher::<Cmd>::new(KeyPlatform::Linux);
    let mut f2 = |p: &mut Peer| {
        let state = p.host.views[A].state().clone();
        keys.dispatch(
            &state,
            "editor",
            KeyEvent::new("F2", Default::default()),
            Duration::ZERO,
            |c| p.session.run_stock(&id, *c, 7, &mut p.host).unwrap(),
        )
        .unwrap()
        .handled
    };
    assert!(f2(&mut p));
    let dialog = get_dialog(&p.host.views[A], &class).unwrap();
    assert_eq!(dialog.config().input.as_ref().unwrap().value, units("abc"));
    let first = dialog.id();
    p.host
        .views
        .get_mut(A)
        .unwrap()
        .dispatch(&[TransactionSpec {
            selection: Some(&EditorSelection::single(5, 5)),
            ..Default::default()
        }])
        .unwrap();
    assert!(f2(&mut p));
    assert_eq!(p.host.refreshed, [units("d")]);
    assert!(
        p.session
            .finish_rename(&id, first, None, &mut p.host)
            .unwrap()
    );
    assert_eq!(p.poll(), SessionPoll::Idle);
    assert!(f2(&mut p));
    assert!(
        !p.session
            .finish_rename(&id, first, Some(vec![]), &mut p.host)
            .unwrap()
    );
    let second = get_dialog(&p.host.views[A], &class).unwrap().id();
    assert!(
        p.session
            .finish_rename(&id, second, Some(vec![0xd800]), &mut p.host)
            .unwrap()
    );
    let req = p.send("textDocument/rename");
    assert_eq!(field(field(&req, "params"), "newName"), r#""\ud800""#);
    assert_eq!(
        field(field(field(&req, "params"), "position"), "character"),
        "4"
    );
    assert!(get_dialog(&p.host.views[A], &class).is_none());
}

#[test]
fn menu_and_keyboard_commands_reach_the_session_and_check_authorization() {
    let (mut p, id, _stock) = stock_peer(false);
    assert_eq!(p.reply(p.epoch.get(), r#"{"capabilities":{"definitionProvider":true,"declarationProvider":{},"implementationProvider":true,"referencesProvider":true,"signatureHelpProvider":{}}}"#), SessionDelivery::Ready);
    p.send("initialized");
    p.send("textDocument/didOpen");
    for (cmd, method) in [
        (Cmd::FormatDocument, "formatting"),
        (Cmd::JumpToDefinition, "definition"),
        (Cmd::JumpToDeclaration, "declaration"),
        (Cmd::JumpToImplementation, "implementation"),
        (Cmd::FindReferences, "references"),
    ] {
        assert!(p.session.run_stock(&id, cmd, 7, &mut p.host).unwrap());
        let req = p.send(&format!("textDocument/{method}"));
        let result = if cmd == Cmd::FindReferences {
            json!([location(A, 1, 2)])
        } else {
            Value::Null
        };
        p.reply(field(&req, "id").parse().unwrap(), &result.to_string());
    }
    assert!(
        !p.session
            .run_stock(&id, Cmd::JumpToTypeDefinition, 7, &mut p.host)
            .unwrap()
    );
    assert!(get_reference_panel_utf16(&p.host.views[A]).is_some());
    assert!(
        p.session
            .run_stock(&id, Cmd::CloseReferencePanel, 7, &mut p.host)
            .unwrap()
    );
    assert!(
        !p.session
            .run_stock(&id, Cmd::CloseReferencePanel, 7, &mut p.host)
            .unwrap()
    );
    assert!(
        !p.session
            .run_stock(&id, Cmd::Signature(Sig::Show), 8, &mut p.host)
            .unwrap()
    );
    let event = KeyEvent::new(
        " ",
        KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        },
    );
    let state = p.host.views[A].state().clone();
    assert!(
        KeyDispatcher::<Cmd>::new(KeyPlatform::Linux)
            .dispatch(&state, "editor", event, Duration::ZERO, |c| p
                .session
                .run_stock(&id, *c, 7, &mut p.host)
                .unwrap())
            .unwrap()
            .handled
    );
    let req = p.send("textDocument/signatureHelp");
    assert!(applied(p.reply(
        field(&req, "id").parse().unwrap(),
        r#"{"signatures":[{"label":"a"},{"label":"b"}]}"#
    )));
    for (cmd, index) in [
        (Sig::Next, 1),
        (Sig::Next, 1),
        (Sig::Previous, 0),
        (Sig::Previous, 0),
    ] {
        assert!(
            p.session
                .run_stock(&id, Cmd::Signature(cmd), 7, &mut p.host)
                .unwrap()
        );
        assert_eq!(p.host.signature(&id).unwrap().active_index(), index);
    }
    assert_eq!(p.poll(), SessionPoll::Idle);
    p.host
        .open(p.session.client(), A, &[0xd800], Extension::group([]));
    assert!(
        !p.session
            .run_stock(&id, Cmd::FormatDocument, 7, &mut p.host)
            .unwrap()
    );
}

#[test]
fn public_commands_match_the_mounted_plugin_trace() {
    let (mut p, id, _) = stock_peer(false);
    p.reply(p.epoch.get(), r#"{"capabilities":{"textDocumentSync":2,"definitionProvider":true,"declarationProvider":true,"implementationProvider":true,"typeDefinitionProvider":true,"renameProvider":true,"referencesProvider":true,"signatureHelpProvider":{}}}"#);
    p.send("initialized");
    p.send("textDocument/didOpen");
    let map = p.session.client().with_workspace(|ws| ws.mapping());
    p.host.edit(A, 0, &units("x"));
    let mapped = p.session.client().with_workspace(|ws| {
        map.map_position(
            ws,
            A,
            codemirror_lsp_client::Position {
                line: 0,
                character: 1,
            },
            Assoc::Before,
            codemirror_state::MapMode::Simple,
        )
        .unwrap()
    });
    let run = |p: &mut Peer, cmd| p.session.run_stock(&id, cmd, 7, &mut p.host).unwrap();
    let mut log = Vec::new();
    let mut heads = Vec::new();
    for (i, (cmd, method)) in [
        (Cmd::JumpToDefinition, "definition"),
        (Cmd::JumpToDeclaration, "declaration"),
        (Cmd::JumpToImplementation, "implementation"),
        (Cmd::JumpToTypeDefinition, "typeDefinition"),
        (Cmd::FormatDocument, "formatting"),
        (Cmd::RenameSymbol, "rename"),
        (Cmd::FindReferences, "references"),
        (Cmd::Signature(Sig::Show), "signatureHelp"),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(run(&mut p, cmd));
        if i == 0 {
            p.send("textDocument/didChange");
        }
        if cmd == Cmd::RenameSymbol {
            let dialog = get_dialog(&p.host.views[A], &units("cm-lsp-rename-panel"))
                .unwrap()
                .id();
            assert!(
                p.session
                    .finish_rename(&id, dialog, Some(units("fresh")), &mut p.host)
                    .unwrap()
            );
        }
        let req: Value = serde_json::from_str(&p.send(&format!("textDocument/{method}"))).unwrap();
        log.push(
            req["method"]
                .as_str()
                .unwrap()
                .strip_prefix("textDocument/")
                .unwrap()
                .to_owned(),
        );
        let result = match cmd {
            Cmd::FormatDocument => Value::Null,
            Cmd::RenameSymbol => {
                assert_eq!(req["params"]["newName"], "fresh");
                Value::Null
            }
            Cmd::FindReferences => json!([location(A, 0, 1)]),
            Cmd::Signature(_) => json!({"signatures":[{"label":"a"},{"label":"b"}]}),
            _ => json!([location(A, i + 1, i + 2), location(A, 0, 1)]),
        };
        p.reply(req["id"].as_i64().unwrap() as i32, &result.to_string());
        if i < 4 {
            heads.push(p.host.views[A].state().selection().main().head());
        }
    }
    let close = [
        run(&mut p, Cmd::CloseReferencePanel),
        run(&mut p, Cmd::CloseReferencePanel),
    ];
    let mut labels = Vec::new();
    for command in [
        None,
        Some(Sig::Next),
        Some(Sig::Next),
        Some(Sig::Previous),
        Some(Sig::Previous),
    ] {
        if let Some(sig) = command {
            assert!(run(&mut p, Cmd::Signature(sig)));
        }
        labels.push(String::from_utf16(&p.host.signature(&id).unwrap().signature().label).unwrap());
    }
    assert_eq!(
        json!({"log":log,"mapped":mapped,"heads":heads,"close":close,"labels":labels}),
        pin()["commands"]
    );
}

#[test]
fn managed_notification_chain_uses_raw_params_and_never_opens_a_uri() {
    let (mut p, _, _stock) = stock_peer(false);
    p.ready();
    let trace = RefCell::new(vec![]);
    let raw = r#"{ "text": "\u0061" }"#;
    let mut cfg = p.session.notification_config();
    cfg.handlers.insert(
        "custom".into(),
        Box::new(|_, s| {
            assert_eq!(s, Some(raw));
            trace.borrow_mut().push("client");
            false
        }),
    );
    let mut ext = Utf16NotificationHandlers::new();
    ext.insert(
        "custom".into(),
        Box::new(|_, s| {
            assert_eq!(s, Some(raw));
            trace.borrow_mut().push("extension");
            true
        }),
    );
    cfg.extensions
        .insert(0, Utf16NotificationExtension::Handlers(ext));
    cfg.unhandled = Some(Box::new(|_, _, _| trace.borrow_mut().push("unhandled")));
    let msg = format!(r#"{{"jsonrpc":"2.0","method":"custom","params":{raw}}}"#);
    p.session
        .receive_with_handlers(p.epoch, msg.as_bytes(), &mut p.host, &mut cfg)
        .unwrap();
    assert_eq!(*trace.borrow(), ["client", "extension"]);
    notify(
        &mut p,
        "window/logMessage",
        r#"{"type":2,"message":"\udfff"}"#,
    );
    assert_eq!(
        p.host.logs,
        [(
            WindowLogLevel::Warning,
            [units("[lsp] "), vec![0xdfff]].concat()
        )]
    );
    p.host.deny = Some(A.into());
    let show = r#"{"type":3,"message":"<script>\ud800"}"#;
    notify(&mut p, "window/showMessage", show);
    let class = units("cm-lsp-message");
    assert!(get_dialog(&p.host.views[A], &class).is_none());
    p.host.deny = None;
    notify(&mut p, "window/showMessage", show);
    assert_eq!(
        get_dialog(&p.host.views[A], &class).unwrap().config().label,
        [units("<script>"), vec![0xd800]].concat()
    );
    p.host.edit_before_update = true;
    let batch = r#"{"uri":"memory:a","diagnostics":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},"message":"old draft"}]}"#;
    notify(&mut p, "textDocument/publishDiagnostics", batch);
    assert_eq!(diagnostic_count(p.host.views[A].state()).unwrap(), 0);
    notify(&mut p, "textDocument/publishDiagnostics", batch);
    assert_eq!(diagnostic_count(p.host.views[A].state()).unwrap(), 1);
    assert!(p.host.displayed.is_empty());
    let old = p.epoch;
    (p.epoch, _) = p.session.connect(Default::default()).unwrap();
    assert_eq!(
        p.session
            .receive_with_handlers(old, msg.as_bytes(), &mut p.host, &mut cfg)
            .unwrap(),
        SessionDelivery::Ignored
    );
    assert_eq!(*trace.borrow(), ["client", "extension"]);
}

#[test]
fn stock_drive_keeps_triggered_signature_and_hover_uses_the_installed_source() {
    use codemirror_view::view::utf16::tooltips::{
        HoverPointer, HoverSession, HoverSide, HoverTarget,
    };
    let (mut p, id, stock) = stock_peer(false);
    p.reply(p.epoch.get(), r#"{"capabilities":{"textDocumentSync":2,"hoverProvider":true,"signatureHelpProvider":{"triggerCharacters":["("]},"typeDefinitionProvider":true}}"#);
    p.send("initialized");
    p.send("textDocument/didOpen");
    stock.drive(&mut p.session, 7, &mut p.host).unwrap();
    events::type_units(p.host.views.get_mut(A).unwrap(), &[40]);
    stock.drive(&mut p.session, 7, &mut p.host).unwrap();
    p.send("textDocument/didChange");
    let sig = p.send("textDocument/signatureHelp");
    assert_eq!(
        field(field(field(&sig, "params"), "context"), "triggerKind"),
        "2"
    );
    p.reply(field(&sig, "id").parse().unwrap(), "null");
    assert!(
        p.session
            .run_stock(&id, Cmd::JumpToTypeDefinition, 7, &mut p.host)
            .unwrap()
    );
    p.send("textDocument/typeDefinition");

    let mut hover = HoverSession::default();
    let state = p.host.views[A].state().clone();
    hover.pointer_move(
        &state,
        p.start,
        HoverPointer {
            position: Some(2),
            range_position: Some(2),
            over_tooltip: None,
        },
        |_| panic!("nothing to close"),
    );
    let at = hover.next_deadline().unwrap();
    let call = hover
        .poll(
            &state,
            at,
            Some(HoverTarget {
                pos: 2,
                side: HoverSide::After,
            }),
        )
        .unwrap();
    assert!(
        !StockEditor::new(id.clone())
            .hover_request(&mut p.session, call, 7, &p.host)
            .unwrap()
    );
    assert!(
        stock
            .hover_request(&mut p.session, call, 7, &p.host)
            .unwrap()
    );
    let req = p.send("textDocument/hover");
    assert_eq!(
        field(field(field(&req, "params"), "position"), "character"),
        "2"
    );
    p.host.overlay_token = None;
    assert!(!applied(p.reply(
        field(&req, "id").parse().unwrap(),
        r#"{"contents":"late"}"#
    )));
}

#[test]
fn server_completion_selects_real_providers_without_hiding_language_data() {
    let pin = pin();
    for replace in [false, true] {
        let mut p = Peer::new();
        p.reply(
            p.epoch.get(),
            r#"{"capabilities":{"completionProvider":{}}}"#,
        );
        p.send("initialized");
        p.send("textDocument/didOpen");
        let local = ac::ListSource::new(vec![Arc::new(ac::PickedCompletion::from(
            &ac::Completion::new(&units("local")),
        ))])
        .into_source();
        let calls = Arc::new(AtomicU64::new(0));
        let counter = calls.clone();
        let clock = p.clock.clone();
        p.host.open(
            p.session.client(),
            A,
            &[32],
            Extension::group([
                ac::completion_source(Arc::new(move |s, pos, e| {
                    counter.fetch_add(1, Ordering::Relaxed);
                    local(s, pos, e)
                }))
                .with_precedence(Precedence::High),
                ac::autocompletion_with(
                    Default::default(),
                    move || Duration::from_millis(clock.load(Ordering::Relaxed)),
                    ac::compare_completions,
                ),
            ]),
        );
        let v = p.host.views.get_mut(A).unwrap();
        let source = SessionCompletionSource::new(p.session.client().document_id(v).unwrap());
        v.dispatch(&[TransactionSpec {
            effects: &[source.server_completion(replace).append()],
            ..Default::default()
        }])
        .unwrap();
        let data = v.state().language_data_objects(1, Assoc::Before).unwrap();
        let actual: Vec<_> = data
            .iter()
            .filter_map(|d| {
                if d.get::<ac::CompletionSource>("autocomplete").is_some() {
                    Some("local")
                } else {
                    d.get::<ac::DeferredCompletionSource>("autocomplete")
                        .map(|_| "remote")
                }
            })
            .collect();
        let expected = &pin["completion"][replace.to_string()];
        assert_eq!(json!(actual), expected["positional"]);
        v.dispatch(&[TransactionSpec {
            effects: &[ac::completion_active_effect(true)],
            ..Default::default()
        }])
        .unwrap();
        p.host.overlay_token = Some(7);
        p.send("textDocument/didClose");
        p.send("textDocument/didOpen");
        p.at(100);
        source
            .drive(&mut p.session, p.host.views.get_mut(A).unwrap(), 7)
            .unwrap();
        let req = p.send("textDocument/completion");
        assert!(applied(p.reply(
            field(&req, "id").parse().unwrap(),
            r#"[{"label":"remote"}]"#
        )));
        p.at(200);
        source
            .drive(&mut p.session, p.host.views.get_mut(A).unwrap(), 7)
            .unwrap();
        let rows: Vec<_> = ViewCompletions::get(&p.host.views[A])
            .unwrap()
            .session
            .displayed_rows()
            .iter()
            .map(|r| String::from_utf16(&r.item.label).unwrap())
            .collect();
        assert_eq!(json!(rows), expected["labels"]);
        assert_eq!(json!(calls.load(Ordering::Relaxed)), expected["localCalls"]);
        assert_eq!(p.poll(), SessionPoll::Idle);
    }
}
