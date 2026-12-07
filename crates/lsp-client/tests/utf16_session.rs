use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use codemirror_lsp_client::{
    Utf16LspClient,
    features::Utf16NavigationKind,
    references::get_reference_panel_utf16,
    rpc::RequestId,
    utf16_session::{SessionCommand, SessionDelivery, SessionPoll, Utf16Session, Utf16SessionHost},
};
use codemirror_state::utf16::{
    ChangePermission, ChangeSpec, EditorSelection, EditorState, Extension, StateConfig, TextInput,
    TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json, value::RawValue};

#[path = "utf16_session/deferred_workspace.rs"]
mod deferred_workspace;
#[path = "utf16_session/events.rs"]
mod events;
#[path = "utf16_session/stock.rs"]
mod stock;
#[cfg(unix)]
#[path = "utf16_session/ty.rs"]
mod ty;
#[path = "utf16_session/workspace.rs"]
mod workspace;

const A: &str = "memory:a";
const B: &str = "memory:b";

#[derive(Default)]
struct Host {
    views: BTreeMap<String, EditorView>,
    retained: BTreeMap<String, codemirror_lsp_client::WorkspaceDocument>,
    displayed: Vec<String>,
    workspace_calls:
        Option<std::collections::VecDeque<codemirror_lsp_client::utf16_session::WorkspaceRequest>>,
    close_panel_on_display: bool,
    overlay_token: Option<u64>,
    overlay: Option<codemirror_lsp_client::utf16_session::SessionOverlay>,
    deny: Option<String>,
    logs: Vec<(codemirror_lsp_client::WindowLogLevel, Vec<u16>)>,
    refreshed: Vec<Vec<u16>>,
    edit_before_update: bool,
}
impl Host {
    fn open(&mut self, client: &Utf16LspClient, uri: &str, text: &[u16], extra: Extension) {
        self.views.remove(uri);
        self.views.insert(
            uri.into(),
            EditorView::new(
                EditorState::new_with_extensions(
                    TextInput::Units(text),
                    EditorSelection::single(1, 1),
                    Extension::group([client.plugin(uri, "text"), extra]),
                )
                .unwrap(),
            ),
        );
    }
    fn edit(&mut self, uri: &str, at: usize, units: &[u16]) {
        self.views
            .get_mut(uri)
            .unwrap()
            .dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                    range: at..at,
                    insert: TextInput::Units(units),
                }])),
                ..TransactionSpec::default()
            }])
            .unwrap();
    }
}
impl Utf16SessionHost for Host {
    fn workspace_requests(
        &mut self,
    ) -> Option<
        &mut std::collections::VecDeque<codemirror_lsp_client::utf16_session::WorkspaceRequest>,
    > {
        self.workspace_calls.as_mut()
    }
    fn log_message(&mut self, level: codemirror_lsp_client::WindowLogLevel, message: &[u16]) {
        self.logs.push((level, message.into()));
    }
    fn refresh_rename(
        &mut self,
        _: &codemirror_lsp_client::Utf16DocumentId,
        _: codemirror_view::view::utf16::panels::DialogId,
        value: &[u16],
    ) -> bool {
        self.refreshed.push(value.into());
        true
    }
    fn overlay_allowed(&self, id: &codemirror_lsp_client::Utf16DocumentId, token: u64) -> bool {
        id.uri() == A && self.overlay_token == Some(token)
    }
    fn signature(
        &self,
        _: &codemirror_lsp_client::Utf16DocumentId,
    ) -> Option<&codemirror_lsp_client::signature::Utf16SignaturePlan> {
        match &self.overlay {
            Some(codemirror_lsp_client::utf16_session::SessionOverlay::Signature(
                codemirror_lsp_client::signature::Utf16SignatureEffect::Show(plan),
            )) => Some(plan),
            _ => None,
        }
    }
    fn present_overlay(
        &mut self,
        _: &codemirror_lsp_client::Utf16DocumentId,
        _: u64,
        overlay: codemirror_lsp_client::utf16_session::SessionOverlay,
    ) -> bool {
        if !matches!(
            &overlay,
            codemirror_lsp_client::utf16_session::SessionOverlay::Signature(
                codemirror_lsp_client::signature::Utf16SignatureEffect::Keep
            )
        ) {
            self.overlay = Some(overlay);
        }
        true
    }
    fn view(&self, uri: &str) -> Option<&EditorView> {
        self.views.get(uri)
    }
    fn request_file(
        &mut self,
        uri: &str,
        client: &Utf16LspClient,
    ) -> Option<codemirror_lsp_client::Utf16DocumentId> {
        if self.deny.as_deref() == Some(uri) {
            return None;
        }
        if uri == workspace::LAZY && !self.retained.contains_key(uri) {
            self.retain(client, uri, "go 🦀!");
        }
        self.retained
            .get(uri)
            .map(|f| f.id().clone())
            .or_else(|| client.document_id(self.view(uri)?))
    }
    fn display(&mut self, uri: &str, client: &Utf16LspClient) -> Option<&mut EditorView> {
        self.displayed.push(uri.into());
        if std::mem::take(&mut self.close_panel_on_display) {
            let v = self.views.get_mut(A).unwrap();
            let plan =
                codemirror_lsp_client::references::close_reference_panel_utf16(v.state()).unwrap();
            v.dispatch(&[plan.as_spec()]).unwrap();
        }
        if self.deny.as_deref() == Some(uri) {
            return None;
        }
        if self.retained.contains_key(uri) && !self.views.contains_key(uri) {
            self.mount(client, uri);
        }
        if uri == B && !self.views.contains_key(uri) {
            self.open(client, B, &[0xd800, 98, 99], Extension::group([]));
        }
        self.views.get_mut(uri)
    }
    fn workspace_updates(
        &mut self,
        uris: &[&str],
        client: &Utf16LspClient,
    ) -> Option<Vec<&mut EditorView>> {
        if self.deny.as_deref().is_some_and(|u| uris.contains(&u)) {
            return None;
        }
        for uri in uris {
            if self.retained.contains_key(*uri) && !self.views.contains_key(*uri) {
                self.mount(client, uri);
            }
        }
        self.authorize_updates(uris)
    }
    fn authorize_updates(&mut self, uris: &[&str]) -> Option<Vec<&mut EditorView>> {
        if self.deny.as_deref().is_some_and(|uri| uris.contains(&uri)) {
            return None;
        }
        if std::mem::take(&mut self.edit_before_update) {
            self.edit(uris[0], 0, &[0xd800]);
        }
        let mut views: BTreeMap<_, _> = self
            .views
            .iter_mut()
            .map(|(u, v)| (u.as_str(), v))
            .collect();
        uris.iter().map(|u| views.remove(u)).collect()
    }
}
struct Peer {
    session: Utf16Session,
    epoch: RequestId,
    host: Host,
    clock: Arc<AtomicU64>,
    start: Instant,
    initialize: String,
}
impl Peer {
    fn new() -> Self {
        let clock = Arc::new(AtomicU64::new(0));
        let now = clock.clone();
        let start = Instant::now();
        let mut session = Utf16Session::with_clock(move || {
            start + Duration::from_millis(now.load(Ordering::Relaxed))
        });
        let mut host = Host::default();
        host.open(session.client(), A, &[97, 98, 99], Extension::group([]));
        let (epoch, initialize) = session.connect(Default::default()).unwrap();
        Self {
            session,
            epoch,
            host,
            clock,
            start,
            initialize,
        }
    }
    fn at(&mut self, millis: u64) {
        self.clock.store(millis, Ordering::Relaxed);
    }
    fn deadline(&self) -> Option<u128> {
        self.session
            .next_deadline()
            .map(|t| (t - self.start).as_millis())
    }
    fn poll(&mut self) -> SessionPoll {
        self.session.poll(&self.host).unwrap()
    }
    fn send(&mut self, method: &str) -> String {
        let SessionPoll::Send(body) = self.poll() else {
            panic!("missing {method}")
        };
        assert_eq!(field(&body, "method"), Value::from(method).to_string());
        body
    }
    fn reply(&mut self, id: i32, result: &str) -> SessionDelivery {
        self.session
            .receive(
                self.epoch,
                format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{result}}}"#).as_bytes(),
                &mut self.host,
            )
            .unwrap()
    }
    fn ready(&mut self) {
        assert_eq!(self.reply(self.epoch.get(), r#"{"capabilities":{"textDocumentSync":2,"referencesProvider":true,"definitionProvider":{},"renameProvider":true}}"#), SessionDelivery::Ready);
        self.send("initialized");
        self.send("textDocument/didOpen");
    }
    fn queue(&mut self, cmd: SessionCommand) {
        let id = self
            .session
            .client()
            .document_id(self.host.view(A).unwrap())
            .unwrap();
        self.session.command(id, cmd).unwrap();
    }
    fn request(&mut self, cmd: SessionCommand, method: &str) -> i32 {
        self.queue(cmd);
        let body = self.send(method);
        field(&body, "id").parse().unwrap()
    }
}
fn field<'a>(raw: &'a str, name: &str) -> &'a str {
    let fields: BTreeMap<String, &RawValue> = serde_json::from_str(raw).unwrap();
    fields[name].get()
}
fn location(uri: &str, from: usize, to: usize) -> Value {
    json!({"uri":uri,"range":{"start":{"line":0,"character":from},"end":{"line":0,"character":to}}})
}
fn applied(result: SessionDelivery) -> bool {
    let SessionDelivery::Command { applied, .. } = result else {
        panic!("{result:?}")
    };
    applied
}

#[test]
fn format_document_uses_attached_indent_even_without_advertised_capability() {
    use codemirror_language::utf16::{INDENT_UNIT, IndentStyle};
    let pin: Value = include_str!("fixtures/lsp_pinned_formatting.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap())
        .find(|row| row["advertised"] == false)
        .unwrap();
    let mut p = Peer::new();
    p.ready(); // This server does not advertise documentFormattingProvider.
    let units: Vec<u16> = serde_json::from_value(pin["lines"][0].clone()).unwrap();
    p.host.open(
        p.session.client(),
        A,
        &units,
        INDENT_UNIT.of(IndentStyle::parse("\t\t").unwrap()),
    );
    p.queue(SessionCommand::Format);
    p.send("textDocument/didClose");
    p.send("textDocument/didOpen");
    let msg: Value = serde_json::from_str(&p.send("textDocument/formatting")).unwrap();
    assert_eq!(msg["params"]["options"], pin["params"]["options"]);
    let id = msg["id"].as_i64().unwrap() as i32;
    assert!(applied(p.reply(id, pin["replyJSON"].as_str().unwrap())));
    let out: Vec<Vec<u16>> = serde_json::from_value(pin["result"].clone()).unwrap();
    assert_eq!(p.host.view(A).unwrap().state().text().to_lines(), out);
}

#[cfg(unix)]
#[test]
#[ignore = "requires RUFF set to the path of the Ruff 0.14.10 executable"]
fn managed_formatting_with_production_ruff_server() {
    use codemirror_lsp_client::transport::{MessageStdio, Program};
    let ruff = std::fs::canonicalize(std::env::var_os("RUFF").expect("set RUFF")).unwrap();
    let version = std::process::Command::new(&ruff)
        .arg("--version")
        .output()
        .unwrap();
    assert!(version.status.success());
    assert_eq!(
        std::str::from_utf8(&version.stdout).unwrap().trim(),
        "ruff 0.14.10"
    );

    // This document is held by the editor. Formatting must not create the file.
    let name = format!("codemirror-ruff-{}.py", std::process::id());
    let path = std::path::Path::new("/tmp").join(&name);
    assert!(!path.exists());
    let uri = format!("file:///tmp/{name}");
    let text = "s=\"😀\";z=[1,2]\n";
    let mut session = Utf16Session::default();
    let mut host = Host::default();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&text.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0),
        session.client().plugin(&uri, "python"),
    )
    .unwrap();
    host.views.insert(uri.clone(), EditorView::new(state));
    let id = session
        .client()
        .document_id(host.view(&uri).unwrap())
        .unwrap();
    let mut io = MessageStdio::spawn(&Program::new(ruff).arg("server")).unwrap();
    let (epoch, body) = session
        .connect(
            json!({"rootUri":"file:///tmp","capabilities":{}})
                .as_object()
                .unwrap()
                .clone(),
        )
        .unwrap();
    io.send(&body).unwrap();
    session.command(id.clone(), SessionCommand::Format).unwrap();
    let mut methods = Vec::new();
    let mut formatted = 0;
    let until = Instant::now() + Duration::from_secs(10);
    while formatted < 2 {
        assert!(Instant::now() < until, "Ruff did not finish {methods:?}");
        while io.writable() {
            match session.poll(&host).unwrap() {
                SessionPoll::Send(raw) => {
                    let msg: Value = serde_json::from_str(&raw).unwrap();
                    if let Some(m) = msg["method"].as_str() {
                        methods.push(m.to_owned());
                    }
                    io.send(&raw).unwrap();
                }
                SessionPoll::Idle => break,
                status => panic!("unexpected admission: {status:?}"),
            }
        }
        if let Some(reply) = io.try_receive().unwrap() {
            match session.receive(epoch, &reply, &mut host).unwrap() {
                SessionDelivery::Command { applied: true, .. } => {
                    formatted += 1;
                    let actual =
                        String::from_utf16(&host.view(&uri).unwrap().state().text().to_units())
                            .unwrap();
                    if formatted == 1 {
                        assert_eq!(actual, "s = \"😀\"\nz = [1, 2]\n");
                        let len = actual.encode_utf16().count();
                        host.edit(&uri, len, &"answer=42\n".encode_utf16().collect::<Vec<_>>());
                        session.command(id.clone(), SessionCommand::Format).unwrap();
                    } else {
                        assert_eq!(actual, "s = \"😀\"\nz = [1, 2]\nanswer = 42\n");
                    }
                }
                SessionDelivery::Rejected { error, .. } => {
                    panic!("Ruff rejected formatting: {error:?}")
                }
                _ => {}
            }
        } else {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    assert_eq!(
        methods,
        [
            "initialized",
            "textDocument/didOpen",
            "textDocument/formatting",
            "textDocument/didChange",
            "textDocument/formatting"
        ]
    );
    assert!(!path.exists());
}

#[test]
#[ignore = "requires NODE set to the path of a local Node.js executable"]
fn managed_session_delivers_lossless_commands_over_framed_stdio() {
    use codemirror_lsp_client::rpc::StdioCodec;
    use std::{
        io::{Read, Write},
        process::{Command, Stdio},
    };

    let mut child = Command::new(std::env::var_os("NODE").expect("set NODE"))
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/utf16_session_peer.mjs"
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    let mut decoder = StdioCodec::new(1024, 8192).unwrap();
    let encoder = StdioCodec::new(1024, 8192).unwrap();
    let mut send = |body: &str| {
        input
            .write_all(&encoder.frame_body(body.as_bytes()).unwrap())
            .unwrap()
    };
    let mut receive = |p: &mut Peer| {
        let mut received = None;
        while received.is_none() {
            let mut chunk = [0; 16];
            let len = output.read(&mut chunk).unwrap();
            assert_ne!(len, 0, "peer stopped before reply");
            decoder
                .feed(&chunk[..len], |body| {
                    received = Some(p.session.receive(p.epoch, body, &mut p.host).unwrap())
                })
                .unwrap();
        }
        received.unwrap()
    };
    let mut p = Peer::new();
    send(&p.initialize);
    p.queue(SessionCommand::Navigate(Utf16NavigationKind::Definition));
    assert_eq!(receive(&mut p), SessionDelivery::Ready);
    for method in [
        "initialized",
        "textDocument/didOpen",
        "textDocument/definition",
    ] {
        send(&p.send(method));
    }
    assert!(applied(receive(&mut p)));
    assert_eq!(p.host.view(B).unwrap().state().selection().main().head(), 1);
    send(&p.send("textDocument/didOpen"));
    p.queue(SessionCommand::Rename(vec![0xdc00, 233]));
    send(&p.send("textDocument/rename"));
    assert!(applied(receive(&mut p)));
    p.at(500);
    for _ in 0..2 {
        send(&p.send("textDocument/didChange"));
    }
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn overlay_permission_is_checked_at_admission_and_again_before_decoding_the_reply() {
    use codemirror_lsp_client::{
        features::{Utf16CompletionTrigger, Utf16Documentation},
        utf16_session::{OverlayCommand, SessionOverlay},
    };
    let mut p = Peer::new();
    assert_eq!(
        p.reply(
            p.epoch.get(),
            r#"{"capabilities":{"textDocumentSync":2,"hoverProvider":true}}"#
        ),
        SessionDelivery::Ready
    );
    p.send("initialized");
    p.send("textDocument/didOpen");
    let hover = || SessionCommand::Overlay {
        token: 7,
        command: OverlayCommand::Hover(1),
    };
    p.queue(hover());
    assert_eq!(p.poll(), SessionPoll::Declined);
    p.host.overlay_token = Some(7);
    p.queue(SessionCommand::Overlay {
        token: 7,
        command: OverlayCommand::Completion(Utf16CompletionTrigger::Invoked),
    });
    assert_eq!(p.poll(), SessionPoll::Declined);
    let id = p.request(hover(), "textDocument/hover");
    p.host.overlay_token = None;
    assert!(!applied(p.reply(id, r#"{"bad":"shape"}"#)));
    assert!(p.host.overlay.is_none());
    p.host.overlay_token = Some(7);
    let id = p.request(hover(), "textDocument/hover");
    p.host.edit(A, 0, &[98]);
    assert!(!applied(p.reply(id, r#"{"contents":"obsolete"}"#)));
    p.at(1000);
    p.send("textDocument/didChange");
    let id = p.request(hover(), "textDocument/hover");
    assert!(applied(p.reply(id, r#"{"contents":"\ud800"}"#)));
    let Some(SessionOverlay::Hover(Some(hover))) = p.host.overlay else {
        panic!("missing authorized hover")
    };
    assert_eq!(hover.contents, [Utf16Documentation::Markdown(vec![0xd800])]);
}

#[test]
fn pinned_admission_and_request_deadlines_use_the_same_clock() {
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/utf16_session_timer.json")).unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pkg = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(pin["integrity"], pkg["integrity"]);
    assert_eq!(pin["version"], pkg["version"]);
    let mut p = Peer::new();
    let mut sent = Vec::new();
    let record = |time: u64, body: &str| {
        let obj: BTreeMap<String, &RawValue> = serde_json::from_str(body).unwrap();
        json!([
            time,
            serde_json::from_str::<Value>(obj["method"].get()).unwrap(),
            obj.get("id").map(|id| id.get().parse::<i32>().unwrap())
        ])
    };
    sent.push(record(0, &p.initialize));
    p.session
        .notify("custom/notice", r#"{"label":"\ud800"}"#)
        .unwrap();
    p.queue(SessionCommand::References);
    assert_eq!(
        p.deadline().unwrap(),
        pin["handshakeDeadline"].as_u64().unwrap() as u128
    );
    p.at(2999);
    assert_eq!(p.poll(), SessionPoll::Idle);
    assert_eq!(
        p.reply(1, r#"{"capabilities":{"referencesProvider":true}}"#),
        SessionDelivery::Ready
    );
    sent.push(record(2999, &p.send("initialized")));
    p.send("textDocument/didOpen");
    let notify = p.send("custom/notice");
    assert!(notify.contains(r#""\ud800""#));
    sent.push(record(2999, &notify));
    let req = p.send("textDocument/references");
    sent.push(record(2999, &req));
    assert_eq!(json!(sent), pin["sent"]);
    assert_eq!(
        p.deadline().unwrap(),
        pin["requestDeadline"].as_u64().unwrap() as u128
    );
    p.at(5998);
    assert_eq!(p.poll(), SessionPoll::Idle);
    p.at(5999);
    assert_eq!(p.reply(2, "[]"), SessionDelivery::Ignored);
    assert!(matches!(p.poll(), SessionPoll::TimedOut(id) if id.get()==2));
    assert_eq!(p.deadline(), None);
}

#[test]
fn automatic_sync_replaces_per_view_deadlines_and_reconnect_discards_old_work() {
    let mut p = Peer::new();
    p.ready();
    p.host
        .open(p.session.client(), B, &[98], Extension::group([]));
    p.send("textDocument/didOpen");
    p.at(10);
    p.host.edit(A, 0, &[0xd800]);
    p.at(20);
    p.host.edit(B, 0, &[0xdc00]);
    p.at(30);
    p.host.edit(A, 0, &[65]);
    assert_eq!(p.deadline(), Some(520));
    p.at(519);
    assert_eq!(p.poll(), SessionPoll::Idle);
    p.at(520);
    assert!(p.send("textDocument/didChange").contains(r#"A\ud800abc"#));
    assert!(p.send("textDocument/didChange").contains(r#"\udc00b"#));
    assert_eq!(p.deadline(), Some(530));
    p.at(530);
    assert_eq!(p.poll(), SessionPoll::Idle);
    assert_eq!(p.deadline(), None);
    let old = p.epoch;
    let req = p.request(SessionCommand::References, "textDocument/references");
    p.session.notify("abandoned", "{}").unwrap();
    p.host.edit(A, 0, &[66]);
    (p.epoch, _) = p.session.connect(Default::default()).unwrap();
    assert!(p.epoch.get() > req);
    // Even a forged matching handshake ID on the old transport cannot settle this connection.
    let reused = json!({"jsonrpc":"2.0","id":p.epoch.get(),"result":{"capabilities":{}}});
    assert_eq!(
        p.session
            .receive(old, reused.to_string().as_bytes(), &mut p.host)
            .unwrap(),
        SessionDelivery::Ignored
    );
    p.at(1030);
    assert_eq!(p.poll(), SessionPoll::Idle);
    p.ready();
    p.send("textDocument/didOpen");
    assert!(p.send("textDocument/didChange").contains(r#"BA\ud800abc"#));
    assert_eq!(p.poll(), SessionPoll::Idle);
    assert_eq!(p.reply(req, "[]"), SessionDelivery::Ignored);
    (p.epoch, _) = p.session.connect(Default::default()).unwrap();
    p.queue(SessionCommand::References);
    p.at(4030);
    assert_eq!(p.poll(), SessionPoll::TimedOut(p.epoch));
    assert_eq!(
        p.reply(p.epoch.get(), r#"{"capabilities":{}}"#),
        SessionDelivery::Ignored
    );
    (p.epoch, _) = p.session.connect(Default::default()).unwrap();
    p.ready();
    p.send("textDocument/didOpen");
    assert_eq!(p.poll(), SessionPoll::Idle);
}

#[test]
fn navigation_and_reference_activation_require_the_live_authorized_view() {
    let mut p = Peer::new();
    p.ready();
    let nav = || SessionCommand::Navigate(Utf16NavigationKind::Definition);
    let both = json!([location(B, 2, 3), location(A, 0, 0)]).to_string();
    let req = p.request(nav(), "textDocument/definition");
    p.host.deny = Some(B.into());
    assert!(!applied(p.reply(req, &both)));
    assert_eq!(p.host.displayed, [B]);
    p.host.deny = None;
    let req = p.request(nav(), "textDocument/definition");
    // A later result with non-scalar extension data must not veto the first jump.
    let raw = format!(r#"[{},{{"detail":"\ud800"}}]"#, location(B, 2, 3));
    assert!(applied(p.reply(req, &raw)));
    assert_eq!(p.host.view(B).unwrap().state().selection().main().head(), 2);
    p.send("textDocument/didOpen");
    let req = p.request(SessionCommand::References, "textDocument/references");
    assert!(applied(p.reply(req, &both)));
    let source = p
        .session
        .client()
        .document_id(p.host.view(A).unwrap())
        .unwrap();
    assert_eq!(
        get_reference_panel_utf16(p.host.view(A).unwrap())
            .unwrap()
            .entries()
            .len(),
        2
    );
    p.host.edit(B, 1, &[0xdc00]);
    assert!(p.session.activate_reference(&source, &mut p.host).unwrap());
    assert_eq!(p.host.view(B).unwrap().state().selection().main().head(), 3);
    p.host.views.remove(B);
    let displayed = p.host.displayed.len();
    assert!(!p.session.activate_reference(&source, &mut p.host).unwrap());
    assert_eq!(p.host.displayed.len(), displayed);
    p.send("textDocument/didClose");
    let req = p.request(nav(), "textDocument/definition");
    p.host
        .open(p.session.client(), A, &[97, 98, 99], Extension::group([]));
    assert!(!applied(p.reply(req, &both)));
    assert_eq!(p.host.displayed.len(), displayed);
}

#[test]
fn a_blocked_writer_retains_sync_and_defers_preparation_and_deadlines() {
    let mut p = Peer::new();
    p.ready();
    p.queue(SessionCommand::References);
    p.host.edit(A, 0, &[120]);
    p.at(500);
    p.session.tick().unwrap(); // No writable slot. Capture the first change, not a request.
    p.host.edit(A, 0, &[121]);
    p.at(10_000);
    p.session.tick().unwrap();
    assert_eq!(p.deadline(), None);
    assert!(p.send("textDocument/didChange").contains("xabc"));
    assert!(p.send("textDocument/didChange").contains("yxabc"));
    let req: Value = serde_json::from_str(&p.send("textDocument/references")).unwrap();
    assert_eq!(req["params"]["position"], json!({"line":0,"character":3}));
    assert_eq!(p.deadline(), Some(13_000));
    // A queued command cannot bind a replacement view at the same URI.
    p.queue(SessionCommand::References);
    p.host.open(
        p.session.client(),
        A,
        &[121, 120, 97, 98, 99],
        Extension::group([]),
    );
    p.send("textDocument/didClose");
    p.send("textDocument/didOpen");
    assert_eq!(p.poll(), SessionPoll::Declined);
    assert!(!applied(p.reply(
        req["id"].as_i64().unwrap() as i32,
        &json!([location(A, 0, 1)]).to_string()
    )));
    assert!(get_reference_panel_utf16(p.host.view(A).unwrap()).is_none());
}

#[test]
fn rename_applies_only_complete_authorized_batches_after_filters() {
    let mut p = Peer::new();
    p.ready();
    let rename = || SessionCommand::Rename(vec![0xd800]);
    let reply = r#"{"changes":{"memory:a":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":3}},"newText":"\ud800"}],"memory:b":[{"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":2}},"newText":"\udc00"}]}}"#;
    p.host.open(
        p.session.client(),
        B,
        &[98, 99],
        StateConfig::default()
            .with_change_filter(|_, _| ChangePermission::Reject)
            .into(),
    );
    p.send("textDocument/didOpen");
    let req = p.request(rename(), "textDocument/rename");
    assert!(!applied(p.reply(req, reply)));
    assert_eq!(
        p.host.view(A).unwrap().state().text().to_units(),
        [97, 98, 99]
    );
    p.host
        .open(p.session.client(), B, &[98, 99], Extension::group([]));
    p.send("textDocument/didClose");
    p.send("textDocument/didOpen");
    p.host.deny = Some(B.into());
    let req = p.request(rename(), "textDocument/rename");
    assert!(!applied(p.reply(req, reply)));
    assert_eq!(
        p.host.view(A).unwrap().state().text().to_units(),
        [97, 98, 99]
    );
    p.host.deny = None;
    p.queue(rename());
    let body = p.send("textDocument/rename");
    assert!(body.contains(r#""newName":"\ud800""#));
    let id = field(&body, "id").parse().unwrap();
    assert!(applied(p.reply(id, reply)));
    assert_eq!(p.host.view(A).unwrap().state().text().to_units(), [0xd800]);
    assert_eq!(
        p.host.view(B).unwrap().state().text().to_units(),
        [98, 0xdc00]
    );
    p.at(500);
    assert!(p.send("textDocument/didChange").contains(r#"\ud800"#));
    assert!(p.send("textDocument/didChange").contains(r#"\udc00"#));
    assert_eq!(p.poll(), SessionPoll::Idle);
}
