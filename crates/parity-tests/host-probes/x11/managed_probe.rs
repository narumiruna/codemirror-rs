//! Two explicitly authorized in-memory files. Neither URIs nor documentation perform I/O.
#[path = "managed_docs.rs"]
mod docs;
use crate::layout::{Layout, ROW_HEIGHT, TEXT_LEFT, TEXT_TOP, pixel};
use codemirror_rs::{
    Assoc, Text,
    autocomplete::utf16::{CompletionStep, ViewCompletions},
    lsp::{
        LanguageServerCommand, Utf16DocumentId, Utf16LspClient, WorkspaceDocument,
        features::Utf16NavigationKind,
        references::get_reference_panel_utf16,
        rpc::RequestId,
        signature::{Utf16SignatureEffect, Utf16SignaturePlan},
        transport::{MessageStdio, Program},
        utf16_session::{
            OverlayCommand, SessionCommand, SessionDelivery, SessionOverlay, SessionPoll,
            Utf16Session, Utf16SessionHost, WorkspaceRequest, stock::StockEditor,
        },
    },
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Text as Units, TextInput,
        view::{
            EditorView, TransactionStep,
            keymap::{KeyDispatcher, KeyEvent, KeyModifiers, KeyPlatform},
            panels::get_dialog,
        },
    },
    view::selection_layers::SelectionGeometry,
};
use gpui::{
    Context, FocusHandle, IntoElement, KeyDownEvent, MouseMoveEvent, Render, TextRun, Window, div,
    prelude::*, px, rgb,
};
use std::{collections::VecDeque, path::PathBuf, time::Duration};

const URI: &str = "memory:overlay";

const TARGET: &str = "custom:/lib";

struct Overlays {
    calls: VecDeque<WorkspaceRequest>,
    file: WorkspaceDocument,
    target: Option<EditorView>,
    view: EditorView,
    stock: StockEditor,
    id: Utf16DocumentId,
    token: u64,
    allowed: bool,
    shown: Option<SessionOverlay>,
    selected: usize,
}
impl Utf16SessionHost for Overlays {
    fn workspace_requests(&mut self) -> Option<&mut VecDeque<WorkspaceRequest>> {
        Some(&mut self.calls)
    }
    fn view(&self, uri: &str) -> Option<&EditorView> {
        match uri {
            URI => Some(&self.view),
            TARGET => self.target.as_ref(),
            _ => None,
        }
    }
    fn request_file(&mut self, uri: &str, client: &Utf16LspClient) -> Option<Utf16DocumentId> {
        match uri {
            TARGET => Some(self.file.id().clone()),
            URI => client.document_id(&self.view),
            _ => None,
        }
    }
    fn display(&mut self, uri: &str, client: &Utf16LspClient) -> Option<&mut EditorView> {
        if uri != TARGET {
            return None;
        }
        let doc = client.with_workspace(|ws| ws.file(self.file.id()).unwrap().draft().clone());
        Some(self.target.get_or_insert_with(|| {
            EditorView::new(
                EditorState::new_with_extensions(
                    TextInput::Text(&doc),
                    EditorSelection::single(0, 0),
                    client.document_plugin(&self.file),
                )
                .unwrap(),
            )
        }))
    }
    fn authorize_updates(&mut self, uris: &[&str]) -> Option<Vec<&mut EditorView>> {
        (uris == [URI]).then(|| vec![&mut self.view])
    }
    fn overlay_allowed(&self, source: &Utf16DocumentId, token: u64) -> bool {
        self.allowed && self.token == token && self.id.same_lifetime(source)
    }
    fn signature(&self, id: &Utf16DocumentId) -> Option<&Utf16SignaturePlan> {
        match &self.shown {
            Some(SessionOverlay::Signature(Utf16SignatureEffect::Show(plan)))
                if self.id.same_lifetime(id) =>
            {
                Some(plan)
            }
            _ => None,
        }
    }
    fn present_overlay(
        &mut self,
        id: &Utf16DocumentId,
        token: u64,
        overlay: SessionOverlay,
    ) -> bool {
        if !self.overlay_allowed(id, token) {
            return false;
        }
        match overlay {
            SessionOverlay::Signature(Utf16SignatureEffect::Keep) => {}
            SessionOverlay::Signature(Utf16SignatureEffect::Clear)
            | SessionOverlay::Hover(None)
            | SessionOverlay::Completion(None) => self.shown = None,
            other => {
                self.selected = 0;
                self.shown = Some(other);
            }
        }
        true
    }
}
impl Overlays {
    fn close(&mut self) {
        ViewCompletions::get_mut(&mut self.view)
            .unwrap()
            .session
            .close_completion();
        self.allowed = false;
        self.token += 1;
        self.shown = None;
    }
    fn text(&self) -> String {
        let state = self.view.state();
        String::from_utf16_lossy(&state.slice_doc(0..state.text().len()).unwrap())
    }
    fn labels(&self) -> Vec<String> {
        docs::rows(self.shown.as_ref(), &self.view)
            .iter()
            .map(|row| row.runs().into_iter().map(|r| r.text).collect())
            .collect()
    }
    fn references(&self) -> impl Iterator<Item = String> {
        get_reference_panel_utf16(&self.view)
            .into_iter()
            .flat_map(|p| p.entries())
            .filter_map(|r| {
                let e = r.preview.as_ref()?;
                Some(format!(
                    "{}:{}: {}|{}|{}",
                    e.file_name,
                    e.line_number,
                    String::from_utf16_lossy(&e.before),
                    String::from_utf16_lossy(&e.matched),
                    String::from_utf16_lossy(&e.after)
                ))
            })
    }
    fn error(&self) -> Option<String> {
        let d = get_dialog(
            &self.view,
            &"cm-lsp-message-error".encode_utf16().collect::<Vec<_>>(),
        )?;
        Some(String::from_utf16_lossy(&d.config().label))
    }
}
pub struct ManagedProbe {
    host: Overlays,
    session: Utf16Session,
    io: MessageStdio,
    epoch: RequestId,
    keys: KeyDispatcher<LanguageServerCommand>,
    focus: FocusHandle,
    layout: Option<Layout>,
    hit: Option<usize>,
    synced: bool,
    doc_hit: Option<String>,
    hover_held: bool,
    reopened: bool,
    frame: u32,
}
impl ManagedProbe {
    pub fn new(win: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut session = Utf16Session::default();
        let mut view = EditorView::new(
            EditorState::new_with_extensions(
                TextInput::Units(&"🦀al".encode_utf16().collect::<Vec<_>>()),
                EditorSelection::single(4, 4),
                codemirror_rs::utf16::Extension::group([]),
            )
            .unwrap(),
        );
        let stock = session.attach_stock(&mut view, URI, "text").unwrap();
        let id = session.client().document_id(&view).unwrap();
        let file = session
            .client()
            .open_document(
                TARGET,
                "text",
                Units::from_units(&"go symbol".encode_utf16().collect::<Vec<_>>()).unwrap(),
            )
            .unwrap();
        let mut args = std::env::args_os().skip(2);
        let program = Program::new(PathBuf::from(
            args.next().expect("absolute Node executable"),
        ))
        .arg(args.next().expect("test peer path"));
        let mut io = MessageStdio::spawn(&program).unwrap();
        let (epoch, body) = session.connect(Default::default()).unwrap();
        io.send(&body).unwrap();
        let focus = cx.focus_handle();
        focus.focus(win, cx);
        cx.spawn_in(win, async move |entity, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(10))
                    .await;
                if entity
                    .update_in(cx, |v: &mut Self, w, cx| v.pump(w, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            host: Overlays {
                calls: VecDeque::new(),
                view,
                file,
                target: None,
                stock,
                id,
                token: 0,
                allowed: false,
                shown: None,
                selected: 0,
            },
            session,
            io,
            epoch,
            keys: KeyDispatcher::new(KeyPlatform::Linux),
            focus,
            layout: None,
            hit: None,
            synced: false,
            doc_hit: None,
            hover_held: false,
            reopened: false,
            frame: 0,
        }
    }
    fn pump(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.host.allowed && !self.focus.is_focused(w) {
            self.host.close();
            cx.notify();
        }
        // Resolve one preview per host wake in reverse order. Display receipts
        // wait for local input. No peer message releases a receipt.
        if matches!(self.host.calls.back(), Some(WorkspaceRequest::File(_))) {
            let Some(WorkspaceRequest::File(call)) = self.host.calls.pop_back() else {
                unreachable!()
            };
            if self.host.calls.is_empty() {
                assert_eq!(call.uri(), "https://denied.invalid/");
                assert!(get_reference_panel_utf16(&self.host.view).is_none());
            }
            if matches!(
                call.complete(
                    &self.session,
                    &mut self.host,
                    Utf16SessionHost::request_file
                )
                .unwrap(),
                SessionDelivery::Command { applied: true, .. }
            ) {
                let entries = get_reference_panel_utf16(&self.host.view)
                    .unwrap()
                    .entries();
                let order = entries
                    .iter()
                    .map(|r| String::from_utf16_lossy(&r.preview.as_ref().unwrap().matched))
                    .collect::<Vec<_>>()
                    .join(",");
                println!(
                    "contract=preview rows={} text={} hidden={} order={order}",
                    entries.len(),
                    self.host.references().next().unwrap(),
                    self.host.target.is_none()
                );
                cx.notify();
            }
        }
        if let Some(body) = self.io.try_receive().expect("framed peer body") {
            match self
                .session
                .receive(self.epoch, &body, &mut self.host)
                .expect("managed delivery")
            {
                SessionDelivery::Ready => self.report("initial"),
                SessionDelivery::WorkspacePending { .. } => {
                    if matches!(self.host.calls.front(), Some(WorkspaceRequest::File(_))) {
                        let rows = get_reference_panel_utf16(&self.host.view)
                            .map_or(0, |p| p.entries().len());
                        println!(
                            "contract=await-preview calls={} rows={rows}",
                            self.host.calls.len()
                        );
                    }
                }
                SessionDelivery::Notification { method, .. } if method == "probe/hoverHeld" => {
                    self.hover_held = true;
                }
                SessionDelivery::Notification { method, .. } if method == "probe/reopened" => {
                    self.reopened = true;
                }
                SessionDelivery::Rejected { .. } => {
                    println!("contract=error label={}", self.host.error().unwrap());
                }
                SessionDelivery::Command { applied: true, .. } => {
                    self.host
                        .stock
                        .completion
                        .drive(&mut self.session, &mut self.host.view, self.host.token)
                        .unwrap();
                    self.report("show");
                    match &self.host.shown {
                        Some(SessionOverlay::Hover(_)) | None => {
                            let rows = docs::rows(self.host.shown.as_ref(), &self.host.view);
                            let spans = if self.host.shown.is_some() {
                                rows.first()
                            } else {
                                rows.last()
                            }
                            .unwrap()
                            .runs();
                            let kind = if matches!(self.host.shown, Some(SessionOverlay::Hover(_)))
                            {
                                "hover"
                            } else {
                                "completion"
                            };
                            println!(
                                "contract={kind} bold={} code={}",
                                spans.iter().find(|r| r.style.strong).unwrap().text,
                                spans.iter().find(|r| r.style.code).unwrap().text
                            );
                        }
                        Some(SessionOverlay::Signature(_)) => println!(
                            "contract=signature literal={}",
                            self.host.labels().last().unwrap()
                        ),
                        _ => {}
                    }
                }
                SessionDelivery::Command { applied: false, .. } => self.report("discard"),
                SessionDelivery::Notification { method, .. } if method == "probe/synced" => {
                    self.synced = true;
                    self.report("synced");
                }
                other => panic!("unexpected peer event: {other:?}"),
            }
            cx.notify();
        }
        if self.host.allowed {
            self.host
                .stock
                .completion
                .drive(&mut self.session, &mut self.host.view, self.host.token)
                .unwrap();
        }
        self.session.tick().unwrap();
        while self.io.writable() {
            match self.session.poll_with_host(&mut self.host).unwrap() {
                SessionPoll::Send(body) => self.io.send(&body).unwrap(),
                SessionPoll::Idle => break,
                other => panic!("unexpected poll: {other:?}"),
            }
        }
        let frame = self.ready_frame();
        if frame != self.frame {
            self.frame = frame;
            cx.notify();
        }
    }
    // Signal observed session state, not elapsed time or the last injected key.
    fn ready_frame(&self) -> u32 {
        let picker = ViewCompletions::get(&self.host.view).unwrap();
        if self.reopened {
            10
        } else if self.host.error().is_some() {
            9
        } else if self.host.target.is_some() {
            8
        } else if matches!(self.host.calls.back(), Some(WorkspaceRequest::Display(jump)) if jump.rpc_id().is_some())
        {
            7
        } else if get_reference_panel_utf16(&self.host.view).is_some() {
            6
        } else if self.synced {
            5
        } else if picker
            .session
            .keyboard_ready(picker.now(), picker.interaction_delay())
            .is_some()
        {
            match (self.host.selected, self.doc_hit.as_deref()) {
                (1, Some("memory:review")) => 13,
                (1, _) => 11,
                (0, Some("https://cm.invalid/r")) => 12,
                _ => 4,
            }
        } else if matches!(self.host.shown, Some(SessionOverlay::Signature(_))) {
            3
        } else if self.hover_held {
            2
        } else if matches!(self.host.shown, Some(SessionOverlay::Hover(Some(_)))) {
            1
        } else {
            0
        }
    }
    fn reopen(&mut self) {
        assert!(
            self.session
                .activate_reference(&self.host.id.clone(), &mut self.host)
                .unwrap()
        );
        let Some(WorkspaceRequest::Display(old)) = self.host.calls.pop_front() else {
            panic!("missing row")
        };
        self.host.target.take();
        let client = self.session.client();
        client.close_document(&self.host.file).unwrap();
        self.host.file = client
            .open_document(
                TARGET,
                "text",
                Units::from_units(&"other".encode_utf16().collect::<Vec<_>>()).unwrap(),
            )
            .unwrap();
        self.host.display(TARGET, client).unwrap();
        assert!(
            !old.complete(&self.session, &mut self.host, |_, _, _| panic!(
                "stale display"
            ))
            .unwrap()
        );
        let view = self.host.target.as_ref().unwrap();
        println!(
            "contract=reopen head={} text={}",
            view.state().selection().main().head(),
            String::from_utf16_lossy(&view.state().text().to_units())
        );
    }
    fn report(&self, event: &str) {
        println!(
            "managed={event} text={} head={} rows=[{}] selected={}",
            self.host.text(),
            self.host.view.state().selection().main().head(),
            self.host.labels().join(",").replace('\n', "\\n"),
            self.host.selected
        );
    }
    fn invoke(&mut self, command: OverlayCommand) {
        self.host.token += 1;
        self.host.allowed = true;
        self.session
            .command(
                self.host.id.clone(),
                SessionCommand::Overlay {
                    token: self.host.token,
                    command,
                },
            )
            .unwrap();
    }
    fn motion(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        let y = f64::from(f32::from(e.position.y));
        if !(TEXT_TOP..TEXT_TOP + ROW_HEIGHT).contains(&y)
            && self.host.allowed
            && self.host.shown.is_none()
            && ViewCompletions::get(&self.host.view)
                .unwrap()
                .session
                .ready()
                .is_some()
        {
            return;
        } // Moving into picker documentation must not revoke the picker.
        let at = (TEXT_TOP..TEXT_TOP + ROW_HEIGHT)
            .contains(&y)
            .then(|| {
                self.layout
                    .as_ref()?
                    .hit(f64::from(f32::from(e.position.x)), y)
            })
            .flatten()
            .map(|p| p.position);
        if at == self.hit {
            return;
        }
        self.hit = at;
        self.host.close();
        if let Some(at) = at.filter(|_| self.focus.is_focused(w)) {
            let offset = self.host.text()[..at].encode_utf16().count();
            // Dwell timer is local; revoking the token also invalidates an admitted reply.
            let token = self.host.token;
            cx.spawn_in(w, async move |entity, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let _ = entity.update_in(cx, |v, w, _| {
                    if v.host.token == token && v.focus.is_focused(w) {
                        v.invoke(OverlayCommand::Hover(offset))
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }
    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        match k.key.as_str() {
            "f6" if self.synced => {
                self.session
                    .command(self.host.id.clone(), SessionCommand::References)
                    .unwrap();
            }
            "enter" if self.synced => {
                assert!(
                    self.session
                        .activate_reference(&self.host.id.clone(), &mut self.host)
                        .unwrap()
                );
                assert!(self.host.target.is_none());
            }
            "f8" if self.synced => {
                self.session
                    .command(
                        self.host.id.clone(),
                        SessionCommand::Navigate(Utf16NavigationKind::Definition),
                    )
                    .unwrap();
            }
            "f9" if self.synced => {
                println!(
                    "contract=await-display calls={} hidden={}",
                    self.host.calls.len(),
                    self.host.target.is_none()
                );
                let Some(WorkspaceRequest::Display(jump)) = self.host.calls.pop_back() else {
                    panic!("missing jump")
                };
                let Some(WorkspaceRequest::Display(row)) = self.host.calls.pop_front() else {
                    panic!("missing row")
                };
                assert!(jump.rpc_id().is_some() && row.rpc_id().is_none() && jump.id() != row.id());
                assert!(
                    jump.complete(&self.session, &mut self.host, Utf16SessionHost::display)
                        .unwrap()
                );
                println!(
                    "contract=jump head={}",
                    self.host
                        .target
                        .as_ref()
                        .unwrap()
                        .state()
                        .selection()
                        .main()
                        .head()
                );
                let client = self.session.client();
                let old = client
                    .document_id(self.host.target.as_ref().unwrap())
                    .unwrap();
                self.host.target.take();
                let doc = client
                    .with_workspace(|ws| ws.file(self.host.file.id()).unwrap().draft().clone());
                let changes = ChangeSet::of(
                    doc.len(),
                    [Change::new(0..0, Units::from_units(&[43, 43]).unwrap())],
                )
                .unwrap();
                client
                    .update_document(&self.host.file, &doc, &changes)
                    .unwrap();
                let v = self.host.display(TARGET, client).unwrap();
                assert!(!client.document_id(v).unwrap().same_lifetime(&old));
                assert!(
                    row.complete(&self.session, &mut self.host, Utf16SessionHost::display)
                        .unwrap()
                );
                let v = self.host.target.as_ref().unwrap();
                println!(
                    "contract=replace head={} text={}",
                    v.state().selection().main().head(),
                    String::from_utf16_lossy(&v.state().text().to_units())
                );
            }
            "f10" if self.synced => {
                self.session
                    .command(self.host.id.clone(), SessionCommand::Format)
                    .unwrap();
            }
            "f11" if self.synced => self.reopen(),
            "f12" => {
                assert!(self.host.error().is_some() && self.reopened);
                cx.quit();
                return;
            }
            "escape" => {
                self.host.close();
                self.host.selected = 0;
                self.report("dismiss");
            }
            "space" if k.modifiers.control => {
                if k.modifiers.shift {
                    self.host.token += 1;
                    self.host.allowed = true;
                    let source = self.host.id.clone();
                    let snapshot = self.host.view.state().clone();
                    let event = KeyEvent::new(
                        " ",
                        KeyModifiers {
                            control: true,
                            shift: true,
                            ..Default::default()
                        },
                    );
                    let result = self
                        .keys
                        .dispatch(&snapshot, "editor", event, Duration::ZERO, |command| {
                            self.session
                                .run_stock(&source, *command, self.host.token, &mut self.host)
                                .unwrap()
                        })
                        .unwrap();
                    assert!(result.handled);
                } else {
                    self.host.close();
                    self.host.allowed = true;
                    let driver = ViewCompletions::get_mut(&mut self.host.view).unwrap();
                    assert!(driver.session.start_completion(driver.now()));
                }
            }
            "down" if self.host.allowed => {
                let driver = ViewCompletions::get_mut(&mut self.host.view).unwrap();
                if !driver.session.move_keyboard_selection(
                    true,
                    CompletionStep::Option,
                    driver.now(),
                    driver.interaction_delay(),
                ) {
                    return;
                }
                self.host.selected = driver.session.ready().unwrap().selected_index().unwrap();
                self.report("select");
                println!(
                    "contract=review text={}",
                    self.host.labels().last().unwrap()
                );
            }
            "enter" if self.host.allowed => {
                if !self
                    .session
                    .client()
                    .document_id(&self.host.view)
                    .is_some_and(|id| id.same_lifetime(&self.host.id))
                {
                    return;
                }
                let driver = ViewCompletions::get(&self.host.view).unwrap();
                let Some(ready) = driver
                    .session
                    .keyboard_ready(driver.now(), driver.interaction_delay())
                else {
                    return;
                };
                if let Some(pick) = ready.accept_selected(self.host.view.state()).unwrap() {
                    let step = TransactionStep::apply(pick).unwrap();
                    self.host.view.update([step]).unwrap();
                }
                self.host.close();
                self.host.selected = 0;
                self.report("pick");
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}
impl Render for ManagedProbe {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = Text::new(self.host.text());
        if self.layout.as_ref().is_none_or(|l| !l.matches(&text)) {
            let first = self.layout.is_none();
            let run = TextRun {
                len: text.len(),
                font: gpui::font("DejaVu Sans Mono"),
                color: rgb(0).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let mut layout = Layout::new(w, &text, &[run], false);
            if first {
                println!(
                    "shape-managed {}",
                    layout
                        .caret_rect("🦀a".len(), Assoc::After)
                        .unwrap()
                        .left
                        .round() as i32
                );
            }
            self.layout = Some(layout);
        }
        let anchor = match &self.host.shown {
            Some(SessionOverlay::Hover(Some(h))) => h.tooltip().pos,
            Some(SessionOverlay::Signature(Utf16SignatureEffect::Show(s))) => self
                .session
                .client()
                .with_workspace(|ws| s.anchor(ws))
                .unwrap(),
            _ => self.host.view.state().selection().main().head(),
        };
        // This probe displays one scalar-representable row. Resolve the UTF-16 anchor only for paint.
        let byte = self.host.view.state().slice_doc(0..anchor).unwrap();
        let x = self
            .layout
            .as_mut()
            .unwrap()
            .caret_rect(String::from_utf16_lossy(&byte).len(), Assoc::After)
            .map_or(TEXT_LEFT, |r| r.left);
        let labels = docs::rows(self.host.shown.as_ref(), &self.host.view);
        use codemirror_rs::lsp::documentation::DocSurface;
        let menu = self.host.shown.is_none();
        let menu_len = ViewCompletions::get(&self.host.view)
            .unwrap()
            .session
            .displayed_rows()
            .len();
        let token = self.host.token;
        let selected = self.host.selected;
        let entity = cx.weak_entity();
        // A hit is local data. Reject an old layout; never open a peer-supplied target.
        let hit: codemirror_native_lsp_docs::LinkHit = std::rc::Rc::new(move |href, w, cx| {
            let _ = entity.update(cx, |v, cx| {
                if !v.host.overlay_allowed(&v.host.id, token)
                    || v.host.selected != selected
                    || !v.focus.is_focused(w)
                    || !v
                        .session
                        .client()
                        .document_id(&v.host.view)
                        .is_some_and(|id| id.same_lifetime(&v.host.id))
                {
                    return;
                }
                v.doc_hit = Some(href.to_owned());
                let mut checks = Vec::new();
                for doc in docs::rows(v.host.shown.as_ref(), &v.host.view) {
                    docs::tasks(&doc, &mut checks);
                }
                if checks.is_empty() {
                    println!("contract=review-hit target={href}");
                } else {
                    println!(
                        "contract=table hit={href} tasks={} head={}",
                        checks.join(","),
                        v.host.view.state().selection().main().head()
                    );
                }
                cx.notify();
            });
        });
        div()
            .relative()
            .size_full()
            .bg(rgb(0xffffff))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(Self::motion))
            .font_family("DejaVu Sans Mono")
            .text_size(px(18.))
            .child(
                div()
                    .absolute()
                    .left(pixel(TEXT_LEFT))
                    .top(pixel(TEXT_TOP))
                    .child(text.as_str().to_owned()),
            )
            .children((!labels.is_empty()).then(|| {
                div()
                    .absolute()
                    .left(pixel(x))
                    .top(pixel(TEXT_TOP + ROW_HEIGHT))
                    .bg(rgb(0xe8e8e8))
                    .capture_any_mouse_down(|_, w, _| w.prevent_default())
                    .on_mouse_move(|_, _, cx| cx.stop_propagation())
                    .children(labels.into_iter().enumerate().map(|(i, s)| {
                        div()
                            .when(menu && i == self.host.selected, |d| d.bg(rgb(0x99bbff)))
                            .child(codemirror_native_lsp_docs::paint_document(
                                gpui::SharedString::from(format!("lsp-doc-{token}-{selected}-{i}")),
                                &s,
                                match self.host.shown {
                                    Some(SessionOverlay::Hover(_)) => Some(DocSurface::Hover),
                                    Some(SessionOverlay::Signature(_)) if i > 0 => {
                                        Some(DocSurface::Signature)
                                    }
                                    None if i == menu_len => Some(DocSurface::Completion),
                                    _ => None,
                                },
                                &docs::styles,
                                Some(hit.clone()),
                            ))
                    }))
            }))
            .children(
                self.host
                    .references()
                    .enumerate()
                    .map(|(i, row)| div().absolute().top(px(90. + 24. * i as f32)).child(row)),
            )
            .children(self.host.target.as_ref().map(|v| {
                div().absolute().top(px(145.)).child(format!(
                    "{} [{}]",
                    String::from_utf16_lossy(&v.state().text().to_units()),
                    v.state().selection().main().head()
                ))
            }))
            .children(
                self.host
                    .error()
                    .map(|s| div().absolute().top(px(175.)).child(s)),
            )
            .child(super::scene_marker().bg(rgb(0xc83400 | self.frame)))
    }
}
