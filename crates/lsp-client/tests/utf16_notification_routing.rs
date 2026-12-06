use std::{cell::RefCell, collections::BTreeMap};

use codemirror_lint::lint::{Severity, utf16::batch::diagnostic_count};
use codemirror_lsp_client::{
    LspError, Utf16LspClient, Utf16NotificationAction, Utf16NotificationConfig,
    Utf16NotificationExtension, Utf16NotificationHandler, Utf16NotificationHandlers,
    Utf16WindowMessage, WindowLogLevel,
};
use codemirror_state::utf16::{
    ChangeSpec, EditorSelection, EditorState, TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::{
    EditorView,
    panels::{DialogFocus, PanelPlacement, panel_groups},
};
use serde_json::{Value, json, value::RawValue};

const LOG: &str = "window/logMessage";
const SHOW: &str = "window/showMessage";
const DIAGNOSTICS: &str = "textDocument/publishDiagnostics";
const CUSTOM: &str = "example/notice";

fn view(client: &Utf16LspClient, uri: &str, doc: &[u16]) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(doc),
            EditorSelection::single(0, 0),
            client.plugin(uri, "rust"),
        )
        .unwrap(),
    )
}

fn handlers<'a>(
    client: &'a Utf16LspClient,
    trace: &'a RefCell<Vec<Value>>,
    who: &'static str,
    methods: &[&'static str],
) -> Utf16NotificationHandlers<'a> {
    methods
        .iter()
        .map(|&method| {
            let callback: Box<Utf16NotificationHandler<'a>> = Box::new(move |seen, params| {
                assert!(std::ptr::eq(client, seen));
                trace.borrow_mut().push(json!([who, method, params]));
                params
                    .and_then(|json| serde_json::from_str::<BTreeMap<String, &RawValue>>(json).ok())
                    .and_then(|fields| {
                        serde_json::from_str::<String>(fields.get("claim")?.get()).ok()
                    })
                    .is_some_and(|claim| claim == who)
            });
            (method.into(), callback)
        })
        .collect()
}

#[test]
fn replays_pinned_lossless_notification_precedence_and_actions() {
    let mut rows = include_str!("fixtures/utf16_notification_routing.jsonl")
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
    assert_eq!(
        header["pin"],
        json!([pin["name"], pin["version"], pin["integrity"]])
    );
    let uri = header["uri"].as_str().unwrap();

    let mut client = Utf16LspClient::default();
    client.connected(&json!({"textDocumentSync": 2})).unwrap();
    let trace = RefCell::new(Vec::new());
    let mut config = Utf16NotificationConfig {
        handlers: handlers(&client, &trace, "client", &[LOG, SHOW, CUSTOM]),
        extensions: vec![
            Utf16NotificationExtension::Handlers(handlers(
                &client,
                &trace,
                "first",
                &[LOG, DIAGNOSTICS, CUSTOM],
            )),
            Utf16NotificationExtension::Diagnostics,
            Utf16NotificationExtension::Handlers(handlers(
                &client,
                &trace,
                "last",
                &[LOG, DIAGNOSTICS, CUSTOM],
            )),
        ],
        unhandled: Some(Box::new(|seen, method, params| {
            assert!(std::ptr::eq(&client, seen));
            trace
                .borrow_mut()
                .push(json!(["unhandled", method, params]));
        })),
    };
    let mut displayed = Vec::new();
    let mut attached = None;
    for row in rows {
        if let Some(units) = row.get("open") {
            let units: Vec<u16> = serde_json::from_value(units.clone()).unwrap();
            let mut view = view(&client, uri, &units);
            let from = row["edit"]["from"].as_u64().unwrap() as usize;
            let insert: Vec<u16> = serde_json::from_value(row["edit"]["insert"].clone()).unwrap();
            view.dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                    range: from..from,
                    insert: TextInput::Units(&insert),
                }])),
                ..TransactionSpec::default()
            }])
            .unwrap();
            displayed.push(client.document_id(&view).unwrap());
            attached = Some(view);
            continue;
        }
        // The in-memory host extracts the original params and routes only notifications.
        let fields: BTreeMap<String, &RawValue> =
            serde_json::from_str(row["wire"].as_str().unwrap()).unwrap();
        if !fields.contains_key("id") {
            let method: String = serde_json::from_str(fields["method"].get()).unwrap();
            let params = fields.get("params").map(|raw| raw.get());
            match client
                .receive_notification(&mut config, &displayed, &method, params)
                .unwrap()
            {
                Some(Utf16NotificationAction::Window(Utf16WindowMessage::Log {
                    level,
                    message,
                })) => {
                    let level = match level {
                        WindowLogLevel::Error => "error",
                        WindowLogLevel::Warning => "warning",
                    };
                    trace.borrow_mut().push(json!([level, message]));
                }
                Some(Utf16NotificationAction::Diagnostics(publication)) => {
                    let items: Vec<_> = publication
                        .diagnostics
                        .iter()
                        .map(|item| {
                            let severity = match item.severity {
                                Severity::Error => "error",
                                Severity::Warning => "warning",
                                Severity::Info => "info",
                                Severity::Hint => "hint",
                            };
                            json!([item.range.start, item.range.end, severity, item.message])
                        })
                        .collect();
                    trace.borrow_mut().push(json!([
                        "diagnostics",
                        publication.uri,
                        publication.version,
                        items
                    ]));
                }
                Some(Utf16NotificationAction::Window(Utf16WindowMessage::Show { .. })) => {
                    panic!("unexpected dialog at {}", row["step"]);
                }
                None => {}
            }
        }
        assert_eq!(
            json!(std::mem::take(&mut *trace.borrow_mut())),
            row["trace"],
            "{}",
            row["step"]
        );
    }
    let view = attached.unwrap();
    assert_eq!(diagnostic_count(view.state()).unwrap(), 0);
    assert!(panel_groups(&view).top.is_empty());
    assert_eq!(
        view.state().text().to_units(),
        [65, 0xd83d, 0xdc00, 33, 0xde00, 0xd800, 90]
    );
}

#[test]
fn callbacks_get_original_json_before_builtin_validation() {
    let client = Utf16LspClient::default();
    let malformed_log = Some(r#"{ "message" : "\uD800\udc00\uDFFF", "type" : "x" }"#);
    let mut config = Utf16NotificationConfig {
        extensions: vec![Utf16NotificationExtension::Diagnostics],
        unhandled: Some(Box::new(|_, _, _| {
            panic!("a built-in error must stop routing")
        })),
        ..Utf16NotificationConfig::default()
    };
    config.handlers.insert(
        LOG.into(),
        Box::new(move |seen, params| {
            assert_eq!(params, malformed_log);
            // Attaching and dropping a view takes the workspace write lock.
            let view = view(seen, "file:///memory/callback", &[]);
            assert!(seen.document_id(&view).is_some());
            true
        }),
    );
    assert!(
        client
            .receive_notification(&mut config, &[], LOG, malformed_log)
            .unwrap()
            .is_none()
    );
    config.handlers.clear();
    let mut handlers = Utf16NotificationHandlers::new();
    handlers.insert(
        DIAGNOSTICS.into(),
        Box::new(|_, _| panic!("diagnostics errors must stop routing")),
    );
    config
        .extensions
        .push(Utf16NotificationExtension::Handlers(handlers));
    for (method, params, field) in [
        (LOG, malformed_log, "MessageParams.type"),
        (SHOW, None, "MessageParams.type"),
        (DIAGNOSTICS, None, "PublishDiagnosticsParams"),
    ] {
        assert!(
            matches!(client.receive_notification(&mut config, &[], method, params),
            Err(LspError::InvalidFormat(got)) if got == field)
        );
    }
}

#[test]
fn stock_show_plans_for_the_first_live_displayed_attachment_without_dispatch() {
    let client = Utf16LspClient::default();
    let uri = "file:///memory/show";
    let old = view(&client, uri, &[0xd800]);
    let stale = client.document_id(&old).unwrap();
    drop(old);
    let first = view(&client, uri, &[0xd800]);
    let second = view(&client, "file:///memory/second", &[0xdc00]);
    let displayed = [
        stale,
        client.document_id(&first).unwrap(),
        client.document_id(&second).unwrap(),
    ];
    let params = r#"{"type":3,"message":"\udc00<😀>\ud800"}"#;
    let Some(Utf16NotificationAction::Window(action)) = client
        .receive_notification(
            &mut Utf16NotificationConfig::default(),
            &displayed,
            SHOW,
            Some(params),
        )
        .unwrap()
    else {
        panic!("expected a dialog plan")
    };
    let Utf16WindowMessage::Show {
        target,
        label,
        classes,
        placement,
        focus,
        submit_label,
    } = &action
    else {
        panic!("expected a show action")
    };
    assert_eq!(target.uri(), uri);
    assert_eq!(label, &[0xdc00, 60, 0xd83d, 0xde00, 62, 0xd800]);
    assert_eq!(*classes, ["cm-lsp-message", "cm-lsp-message-info"]);
    assert_eq!(*placement, PanelPlacement::Top);
    assert_eq!(*focus, DialogFocus::None);
    assert_eq!(*submit_label, "OK");
    client.with_workspace(|workspace| {
        assert!(
            action
                .dialog(workspace, &displayed[1], first.state())
                .is_some()
        );
        assert!(
            action
                .dialog(workspace, &displayed[2], second.state())
                .is_none()
        );
    });
    assert!(panel_groups(&first).top.is_empty());
    assert!(panel_groups(&second).top.is_empty());
}
