use super::*;
use codemirror_lsp_client::{Position, features::Utf16Documentation};
use codemirror_state::{
    Assoc, MapMode,
    utf16::{Change, ChangeSet, Text},
};
use codemirror_view::view::utf16::panels::get_dialog;

pub(super) const LAZY: &str = "custom:/lazy";
fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn text(s: &str) -> Text {
    Text::from_units(&units(s)).unwrap()
}

impl Host {
    pub(super) fn retain(&mut self, client: &Utf16LspClient, uri: &str, s: &str) {
        self.retained.insert(
            uri.into(),
            client.open_document(uri, "text", text(s)).unwrap(),
        );
    }
    pub(super) fn mount(&mut self, client: &Utf16LspClient, uri: &str) {
        self.views.remove(uri);
        let file = &self.retained[uri];
        let doc = client.with_workspace(|ws| ws.file(file.id()).unwrap().draft().clone());
        self.views.insert(
            uri.into(),
            EditorView::new(
                EditorState::new_with_extensions(
                    TextInput::Text(&doc),
                    EditorSelection::single(0, 0),
                    client.document_plugin(file),
                )
                .unwrap(),
            ),
        );
    }
}

#[test]
fn lazy_preview_only_opens_an_authorized_key_and_stale_controls_do_not_reopen_it() {
    let mut p = Peer::new();
    p.ready();
    let req = p.request(SessionCommand::References, "textDocument/references");
    let batch = json!([
        location("file:///not-authorized", 0, 1),
        location(LAZY, 3, 5),
        location(A, 0, 2),
        location(LAZY, 5, 6)
    ])
    .to_string();
    assert!(applied(p.reply(req, &batch)));
    let opened: Value = serde_json::from_str(&p.send("textDocument/didOpen")).unwrap();
    assert_eq!(
        opened["params"]["textDocument"],
        json!({"uri":LAZY,"version":0,"text":"go 🦀!","languageId":"text"})
    );
    assert_eq!(p.host.views.len(), 1);
    let source = p.session.client().document_id(&p.host.views[A]).unwrap();
    let first = get_reference_panel_utf16(&p.host.views[A]).unwrap();
    assert_eq!(first.entries().len(), 3);
    assert_eq!(
        first.entries()[0].preview.as_ref().unwrap().matched,
        units("🦀")
    );
    let control = first.id();
    p.host.deny = Some(LAZY.into());
    assert!(
        !p.session
            .activate_reference_row(&source, control, 0, &mut p.host)
            .unwrap()
    );
    assert_eq!(p.host.views.len(), 1);
    let req = p.request(SessionCommand::References, "textDocument/references");
    assert!(applied(p.reply(req, &batch)));
    assert_eq!(
        get_reference_panel_utf16(&p.host.views[A])
            .unwrap()
            .entries()
            .len(),
        1
    );
    p.host.deny = None;
    assert!(
        !p.session
            .activate_reference_row(&source, control, 0, &mut p.host)
            .unwrap()
    );
    let req = p.request(SessionCommand::References, "textDocument/references");
    assert!(applied(p.reply(req, &batch)));
    let panel = get_reference_panel_utf16(&p.host.views[A]).unwrap().id();
    let file = p.host.retained[LAZY].clone();
    let changes = ChangeSet::of(6, [Change::new(0..0, text("+"))]).unwrap();
    p.session
        .client()
        .update_document(&file, &text("go 🦀!"), &changes)
        .unwrap();
    assert!(
        p.session
            .activate_reference_row(&source, panel, 2, &mut p.host)
            .unwrap()
    );
    assert_eq!(p.host.views[LAZY].state().selection().main().head(), 6);
    p.host.close_panel_on_display = true;
    assert!(
        !p.session
            .activate_reference_row(&source, panel, 0, &mut p.host)
            .unwrap()
    );
    assert_eq!(p.host.views[LAZY].state().selection().main().head(), 6);
    p.at(501);
    p.send("textDocument/didChange");
    let req = p.request(SessionCommand::References, "textDocument/references");
    assert!(applied(p.reply(req, &batch)));
    let panel = get_reference_panel_utf16(&p.host.views[A]).unwrap().id();
    assert!(p.session.client().close_document(&file).is_err());
    p.host.views.remove(LAZY);
    p.session.client().close_document(&file).unwrap();
    p.send("textDocument/didClose");
    p.host.retain(p.session.client(), LAZY, "different");
    assert!(p.session.client().close_document(&file).is_err());
    let displayed = p.host.displayed.len();
    assert!(
        !p.session
            .activate_reference_row(&source, panel, 2, &mut p.host)
            .unwrap()
    );
    assert_eq!(p.host.displayed.len(), displayed);
    assert!(p.host.view(LAZY).is_none());
}

#[test]
fn mapping_follows_the_file_across_views_but_an_old_source_reply_cannot_act() {
    let mut p = Peer::new();
    p.ready();
    p.host.views.remove(A);
    p.send("textDocument/didClose");
    let client = p.session.client();
    p.host.retain(client, A, "abc");
    p.host.mount(client, A);
    let file = p.host.retained[A].clone();
    p.send("textDocument/didOpen");
    let req = p.request(
        SessionCommand::Navigate(Utf16NavigationKind::Definition),
        "textDocument/definition",
    );
    let map = p.session.client().with_workspace(|ws| ws.mapping());
    let old = p.session.client().document_id(&p.host.views[A]).unwrap();
    p.host.edit(A, 1, &units("🦀"));
    p.host.mount(p.session.client(), A);
    assert!(!applied(p.reply(req, &location(B, 0, 1).to_string())));
    assert!(p.host.displayed.is_empty());
    p.at(501);
    p.send("textDocument/didChange");
    p.session.client().with_workspace(|ws| {
        assert!(ws.file(&old).is_none());
        assert_eq!(ws.file(file.id()).unwrap().synced(), &text("a🦀bc"));
        assert_eq!(
            map.map_position(
                ws,
                A,
                Position {
                    line: 0,
                    character: 1
                },
                Assoc::After,
                MapMode::Simple
            )
            .unwrap(),
            Some(3)
        );
    });
    p.host.views.remove(A);
    p.session.disconnect();
    (p.epoch, _) = p.session.connect(Default::default()).unwrap();
    p.ready(); // Reconnect still opens the hidden file.
    p.session.client().close_document(&file).unwrap();
    p.host.retain(p.session.client(), A, "a🦀bc");
    assert!(
        p.session
            .client()
            .with_workspace(|ws| map.changes(ws, A).is_none())
    );
}

#[test]
fn rename_can_edit_an_authorized_retained_target_without_display_or_reopen() {
    let mut p = Peer::new();
    p.ready();
    p.host.retain(p.session.client(), LAZY, "target");
    p.send("textDocument/didOpen");
    let edit =
        json!({"changes":{(LAZY):[{"range":location(LAZY,0,6)["range"],"newText":"edited"}]}})
            .to_string();
    p.host.deny = Some(LAZY.into());
    let req = p.request(
        SessionCommand::Rename(units("edited")),
        "textDocument/rename",
    );
    assert!(!applied(p.reply(req, &edit)));
    assert!(p.host.view(LAZY).is_none());
    p.host.deny = None;
    let req = p.request(
        SessionCommand::Rename(units("edited")),
        "textDocument/rename",
    );
    assert!(applied(p.reply(req, &edit)));
    p.host.views.remove(LAZY);
    assert!(p.host.displayed.is_empty());
    p.at(500);
    let change: Value = serde_json::from_str(&p.send("textDocument/didChange")).unwrap();
    assert_eq!(
        change["params"]["contentChanges"],
        json!([{"text":"edited"}])
    );
    assert_eq!(p.poll(), SessionPoll::Idle);
}

#[test]
fn command_errors_and_timeout_only_publish_in_the_original_authorized_editor() {
    let mut p = Peer::new();
    p.ready();
    let class = units("cm-lsp-message-error");
    let error = |p: &mut Peer, id| {
        let body = json!({"jsonrpc":"2.0","id":id,"error":{"code":-32603,"message":"<literal>"}})
            .to_string();
        assert!(matches!(
            p.session
                .receive(p.epoch, body.as_bytes(), &mut p.host)
                .unwrap(),
            SessionDelivery::Rejected { .. }
        ));
    };
    let id = p.request(SessionCommand::Format, "textDocument/formatting");
    p.host.deny = Some(A.into());
    error(&mut p, id);
    assert!(get_dialog(&p.host.views[A], &class).is_none());
    p.host.deny = None;
    let id = p.request(SessionCommand::References, "textDocument/references");
    p.host
        .open(p.session.client(), A, &units("new"), Extension::group([]));
    error(&mut p, id);
    assert!(get_dialog(&p.host.views[A], &class).is_none());
    p.send("textDocument/didClose");
    p.send("textDocument/didOpen");
    let id = p.request(SessionCommand::References, "textDocument/references");
    error(&mut p, id);
    assert_eq!(
        get_dialog(&p.host.views[A], &class).unwrap().config().label,
        units("Finding references failed: <literal>")
    );
    let id = p.request(SessionCommand::Format, "textDocument/formatting");
    p.at(3000);
    assert!(
        matches!(p.session.poll_with_host(&mut p.host).unwrap(),SessionPoll::TimedOut(t) if t.get()==id)
    );
    assert_eq!(
        get_dialog(&p.host.views[A], &class).unwrap().config().label,
        units("Formatting request failed: Request timed out")
    );
    assert_eq!(p.reply(id, "[]"), SessionDelivery::Ignored);
}

#[test]
fn rich_documentation_contains_only_inert_display_text_and_local_styles() {
    let markdown = "## **Bold _and italic_**\n\n- [`label`](file:///denied)\n- ![alt](https://denied.invalid/image)\n\n```text\n<tag>\n```\n\n<custom>raw</custom>";
    let runs = Utf16Documentation::Markdown(units(markdown)).render();
    let result: String = runs.iter().map(|r| r.text.as_str()).collect();
    assert!(
        runs.iter()
            .any(|r| r.style.strong && r.style.emphasis && r.text.starts_with("and italic"))
    );
    assert!(
        runs.iter()
            .any(|r| r.style.code && r.style.link && r.text.starts_with("label"))
    );
    assert!(
        result.contains("alt")
            && result.contains("<tag>")
            && result.contains("<custom>raw</custom>")
            && !result.contains("denied")
    );
    assert!(
        runs.iter()
            .any(|r| r.code_language.as_deref() == Some("text") && r.text.contains("<tag>"))
    );
    let plain = Utf16Documentation::PlainText(units(markdown)).render();
    assert_eq!(plain[0].text, markdown);
    assert_eq!(plain[0].style, Default::default());
}
