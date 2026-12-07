use super::*;
use codemirror_autocomplete::autocomplete::utf16::{
    ViewCompletions, autocompletion_with, compare_completions,
};
use codemirror_lsp_client::{
    Utf16DocumentId, features::Utf16CompletionTrigger, utf16_session::SessionCompletionSource,
};
use codemirror_state::utf16::{APPEND_CONFIG, Text};

impl Peer {
    fn id(&self) -> Utf16DocumentId {
        self.session
            .client()
            .document_id(&self.host.views[A])
            .unwrap()
    }
    fn init_features(&mut self, caps: Value) {
        assert_eq!(
            self.reply(self.epoch.get(), &json!({"capabilities":caps}).to_string()),
            SessionDelivery::Ready
        );
        self.send("initialized");
        self.send("textDocument/didOpen");
        self.host.overlay_token = Some(7);
    }
    fn type_units(&mut self, units: &[u16]) {
        let view = self.host.views.get_mut(A).unwrap();
        type_units(view, units);
    }
    fn choose(&mut self, at: usize) {
        self.host
            .views
            .get_mut(A)
            .unwrap()
            .dispatch(&[TransactionSpec {
                selection: Some(&EditorSelection::single(at, at)),
                ..Default::default()
            }])
            .unwrap();
    }
    fn install_completion(&mut self) -> SessionCompletionSource {
        let source = SessionCompletionSource::new(self.id());
        let time = self.clock.clone();
        let extension = Extension::group([
            autocompletion_with(
                Default::default(),
                move || Duration::from_millis(time.load(Ordering::Relaxed)),
                compare_completions,
            ),
            source.extension(),
        ]);
        self.host
            .views
            .get_mut(A)
            .unwrap()
            .dispatch(&[TransactionSpec {
                effects: &[APPEND_CONFIG.of(extension)],
                ..Default::default()
            }])
            .unwrap();
        source
    }
    fn drive(&mut self, source: &SessionCompletionSource) {
        source
            .drive(&mut self.session, self.host.views.get_mut(A).unwrap(), 7)
            .unwrap();
    }
}
pub(super) fn type_units(view: &mut EditorView, units: &[u16]) {
    let sel = view.state().selection().main();
    view.apply_input(
        sel.from()..sel.to(),
        &Text::from_lines(&[units]).unwrap(),
        None,
    )
    .unwrap()
    .unwrap();
}

#[test]
fn attached_input_and_selection_drive_signature_without_forwarding_updates() {
    let pin: Vec<Value> = include_str!("../fixtures/utf16_signature_schedule.jsonl")
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let mut p = Peer::new();
    p.init_features(pin[0]["capabilities"].clone());
    let id = p.id();
    assert!(p.session.watch_signature(&id, 7, &p.host));
    p.type_units(&[b'(' as u16]);
    p.send("textDocument/didChange");
    let first: Value = serde_json::from_str(&p.send("textDocument/signatureHelp")).unwrap();
    assert_eq!(
        first["params"]["context"],
        json!({"triggerKind":2,"triggerCharacter":"(","isRetrigger":false})
    );
    assert_eq!(first["params"]["position"]["character"], 2);
    let seed = pin
        .iter()
        .find_map(|v| v["input"]["replyJSON"].as_str())
        .unwrap();
    assert!(applied(p.reply(first["id"].as_i64().unwrap() as i32, seed)));
    p.at(10);
    p.choose(1);
    assert_eq!(p.deadline(), Some(260));
    p.at(70);
    p.choose(2);
    assert_eq!(p.deadline(), Some(320));
    p.at(110);
    p.host.edit(A, 0, &[0xd800]);
    p.at(319);
    assert_eq!(p.poll(), SessionPoll::Idle);
    p.at(320);
    p.send("textDocument/didChange");
    let due = p.send("textDocument/signatureHelp");
    let params = field(&due, "params");
    let context = field(params, "context");
    assert_eq!(field(context, "activeSignatureHelp"), seed);
    assert_eq!(field(context, "triggerKind"), "3");
    assert_eq!(field(field(params, "position"), "character"), "3");
    p.at(340);
    p.choose(2);
    assert_eq!(p.deadline(), Some(590));
    p.at(350);
    p.type_units(&[44]);
    p.send("textDocument/didChange");
    let new = p.send("textDocument/signatureHelp");
    assert_eq!(
        field(field(field(&new, "params"), "context"), "triggerCharacter"),
        "\",\""
    );
    assert!(!applied(p.reply(
        field(&due, "id").parse().unwrap(),
        "{\"invalid\":true}"
    )));
    assert!(applied(p.reply(field(&new, "id").parse().unwrap(), "null")));
    p.at(590);
    assert_eq!(p.poll(), SessionPoll::Idle);
    p.session.unwatch_signature(&id);
    p.type_units(&[40]);
    assert_eq!(p.poll(), SessionPoll::Idle);
}

#[test]
fn hosted_source_retries_incomplete_reuses_complete_and_cancels_by_receipt() {
    let mut p = Peer::new();
    p.init_features(json!({"textDocumentSync":2,"completionProvider":{"triggerCharacters":["."]}}));
    let source = p.install_completion();
    p.type_units(&[46]);
    p.at(99);
    p.drive(&source);
    assert_eq!(p.poll(), SessionPoll::Idle);
    p.at(100);
    p.drive(&source);
    p.send("textDocument/didChange");
    let first: Value = serde_json::from_str(&p.send("textDocument/completion")).unwrap();
    assert_eq!(
        first["params"]["context"],
        json!({"triggerKind":2,"triggerCharacter":"."})
    );
    assert!(applied(p.reply(
        first["id"].as_i64().unwrap() as i32,
        r#"{"isIncomplete":true,"items":[{"label":"aardvark"}]}"#
    )));
    p.drive(&source);
    p.type_units(&[97]);
    p.at(200);
    p.drive(&source);
    p.send("textDocument/didChange");
    let retry: Value = serde_json::from_str(&p.send("textDocument/completion")).unwrap();
    assert_eq!(retry["params"]["context"], json!({"triggerKind":1}));
    assert_eq!(retry["params"]["position"]["character"], 3);
    p.type_units(&[97]); // Ordinary typing leaves the query alive for replay.
    assert_eq!(p.poll(), SessionPoll::Idle);
    assert!(applied(p.reply(retry["id"].as_i64().unwrap() as i32,r#"{"itemDefaults":{"editRange":{"start":{"line":0,"character":2},"end":{"line":0,"character":3}}},"items":[{"label":"aardvark"}]}"#)));
    p.drive(&source);
    let rows = ViewCompletions::get(&p.host.views[A])
        .unwrap()
        .session
        .displayed_rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].range, 2..4);
    p.type_units(&[114]);
    p.at(300);
    p.drive(&source);
    assert_eq!(p.poll(), SessionPoll::Idle);
    p.choose(1);
    p.type_units(&[46]);
    p.at(400);
    p.drive(&source);
    p.send("textDocument/didChange");
    let running = p.send("textDocument/completion");
    p.choose(0);
    let cancel = p.send("$/cancelRequest");
    assert_eq!(field(field(&cancel, "params"), "id"), field(&running, "id"));
    assert_eq!(p.poll(), SessionPoll::Idle);
    assert!(!applied(p.reply(
        field(&running, "id").parse().unwrap(),
        "{\"malformed\":true}"
    )));
    p.drive(&source);
    assert!(
        ViewCompletions::get(&p.host.views[A])
            .unwrap()
            .session
            .displayed_rows()
            .is_empty()
    );
}

#[test]
fn implicit_source_context_matches_all_fourteen_pinned_cases() {
    let mut pin = include_str!("../../../parity-tests/tests/fixtures/lsp_completion_trigger.jsonl")
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap());
    let chars: Vec<_> =
        pin.next().unwrap()["capabilities"]["completionProvider"]["triggerCharacters"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().encode_utf16().collect())
            .collect();
    let mut cases = 0;
    for row in pin {
        let units: Vec<_> = row["doc"].as_str().unwrap().encode_utf16().collect();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(units.len(), units.len()),
            Extension::group([]),
        )
        .unwrap();
        let trigger = Utf16CompletionTrigger::for_query(
            &state,
            units.len(),
            row["explicit"].as_bool().unwrap(),
            &chars,
        );
        let actual = trigger.map(|t| match t {
            Utf16CompletionTrigger::Character(c) => {
                json!({"triggerKind":2,"triggerCharacter":String::from_utf16(&[c]).unwrap()})
            }
            _ => json!({"triggerKind":1}),
        });
        assert_eq!(
            actual.as_ref(),
            row["params"].get("context"),
            "{}",
            row["name"]
        );
        cases += 1;
    }
    assert_eq!(cases, 14);
}

#[test]
fn missing_capability_declines_before_synchronizing_a_dirty_document() {
    use codemirror_lsp_client::{features::Utf16NavigationKind, utf16_session::OverlayCommand};
    let mut p = Peer::new();
    p.init_features(json!({"textDocumentSync":2}));
    p.type_units(&[98]);
    for command in [
        SessionCommand::Overlay {
            token: 7,
            command: OverlayCommand::Hover(0),
        },
        SessionCommand::References,
        SessionCommand::Navigate(Utf16NavigationKind::Implementation),
        SessionCommand::Rename(vec![120]),
    ] {
        p.queue(command);
        assert_eq!(p.poll(), SessionPoll::Declined);
    }
    assert_eq!(p.deadline(), Some(500));
    p.at(500);
    p.send("textDocument/didChange");
}

#[test]
fn newer_document_only_typing_start_supersedes_before_writer_admission() {
    let mut p = Peer::new();
    p.init_features(
        json!({"textDocumentSync":2,"signatureHelpProvider":{"triggerCharacters":["("]}}),
    );
    assert!(p.session.watch_signature(&p.id(), 7, &p.host));
    p.type_units(&[40]);
    p.send("textDocument/didChange");
    let first = p.send("textDocument/signatureHelp");
    p.host
        .views
        .get_mut(A)
        .unwrap()
        .dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range: 0..0,
                insert: TextInput::Units(&[40]),
            }])),
            user_event: Some("input.type"),
            ..Default::default()
        }])
        .unwrap();
    // No poll between the second trigger and the reply to the first one.
    assert!(!applied(
        p.reply(field(&first, "id").parse().unwrap(), "{}")
    ));
    p.send("textDocument/didChange");
    p.send("textDocument/signatureHelp");
}

#[test]
fn completion_cannot_publish_after_reconnect_or_token_replacement() {
    for reconnect in [false, true] {
        let mut p = Peer::new();
        p.init_features(json!({"textDocumentSync":2,"completionProvider":{}}));
        let source = p.install_completion();
        p.type_units(&[97]);
        p.at(100);
        p.drive(&source);
        p.send("textDocument/didChange");
        let running = p.send("textDocument/completion");
        assert!(applied(p.reply(
            field(&running, "id").parse().unwrap(),
            r#"[{"label":"aardvark"}]"#
        )));
        let mut token = 7;
        if reconnect {
            (p.epoch, _) = p.session.connect(Default::default()).unwrap();
        } else {
            token = 8;
            p.host.overlay_token = Some(token);
        }
        source
            .drive(&mut p.session, p.host.views.get_mut(A).unwrap(), token)
            .unwrap();
        assert!(
            ViewCompletions::get(&p.host.views[A])
                .unwrap()
                .session
                .displayed_rows()
                .is_empty()
        );
    }
}

#[test]
fn configured_timeout_applies_at_handshake_and_at_admission() {
    let mut p = Peer::new();
    let clock = p.clock.clone();
    let start = p.start;
    p.session = Utf16Session::with_timeout(
        move || start + Duration::from_millis(clock.load(Ordering::Relaxed)),
        17,
    );
    p.host
        .open(p.session.client(), A, &[97], Extension::group([]));
    (p.epoch, _) = p.session.connect(Default::default()).unwrap();
    assert_eq!(p.deadline(), Some(17));
    p.queue(SessionCommand::References);
    p.at(16);
    p.ready();
    let req = p.send("textDocument/references");
    assert_eq!(p.deadline(), Some(33));
    p.at(33);
    assert!(matches!(p.poll(),SessionPoll::TimedOut(id) if id.get().to_string()==field(&req,"id")));
}
