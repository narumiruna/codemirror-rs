//! Route physical keys through the installed stock bindings. The only peer is a
//! synchronous in-process fixture; the only authorized file is the mounted one.
use codemirror_rs::{
    Assoc, MapMode,
    lint::utf16::batch::diagnostic_count,
    lsp::{
        self, LanguageServerCommand as Cmd, LanguageServerExtensions, Position, Utf16DocumentId,
        Utf16LspClient,
        rpc::RequestId,
        signature::{Utf16SignatureEffect, Utf16SignaturePlan},
        utf16_session::{SessionOverlay, SessionPoll, Utf16Session, Utf16SessionHost},
    },
    utf16::{
        ChangeSpec, EditorSelection, EditorState, Text, TextInput, TransactionChanges,
        TransactionSpec,
        view::{
            EditorView,
            keymap::{KeyDispatcher, KeyEvent, KeyModifiers, KeyPlatform},
            panels::get_dialog,
        },
    },
};
use gpui::{Context, FocusHandle, KeyDownEvent, Render, Window, div, prelude::*, px, rgb};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
const URI: &str = "memory:commands";
fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
struct File {
    view: EditorView,
    id: Utf16DocumentId,
    signature: Option<Utf16SignaturePlan>,
}
impl Utf16SessionHost for File {
    fn view(&self, uri: &str) -> Option<&EditorView> {
        (uri == URI).then_some(&self.view)
    }
    fn display(&mut self, uri: &str, _: &Utf16LspClient) -> Option<&mut EditorView> {
        (uri == URI).then_some(&mut self.view)
    }
    fn authorize_updates(&mut self, uris: &[&str]) -> Option<Vec<&mut EditorView>> {
        (uris == [URI]).then(|| vec![&mut self.view])
    }
    fn overlay_allowed(&self, id: &Utf16DocumentId, token: u64) -> bool {
        token == 1 && id.same_lifetime(&self.id)
    }
    fn signature(&self, id: &Utf16DocumentId) -> Option<&Utf16SignaturePlan> {
        self.signature
            .as_ref()
            .filter(|_| id.same_lifetime(&self.id))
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
        if let SessionOverlay::Signature(Utf16SignatureEffect::Show(plan)) = overlay {
            self.signature = Some(plan);
        }
        true
    }
}
pub struct Commands {
    focus: FocusHandle,
    session: Utf16Session,
    epoch: RequestId,
    file: File,
    keys: KeyDispatcher<Cmd>,
    log: Vec<String>,
    heads: Vec<usize>,
    labels: Vec<String>,
    close: Vec<bool>,
    mapped: Option<usize>,
}
impl Commands {
    pub fn new(w: &mut Window, cx: &mut Context<Self>, legacy: bool) -> Self {
        let bundle = if legacy {
            LanguageServerExtensions::legacy()
        } else {
            lsp::language_server_extensions()
        };
        let mut session = Utf16Session::with_extensions(bundle, Instant::now, 3000);
        let mut view = EditorView::new(
            EditorState::new(
                Text::from_units(&units("word here")).unwrap(),
                EditorSelection::single(0, 0),
            )
            .unwrap(),
        );
        session.attach_stock(&mut view, URI, "text").unwrap();
        let id = session.client().document_id(&view).unwrap();
        let (epoch, init) = session
            .connect(lsp::initialize_params(
                bundle.client_capabilities(),
                None,
                None,
                [],
            ))
            .unwrap();
        let init: Value = serde_json::from_str(&init).unwrap();
        let caps = init["params"]["capabilities"]["textDocument"]
            .get("publishDiagnostics")
            .is_some();
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let mut app = Self {
            focus,
            session,
            epoch,
            file: File {
                view,
                id,
                signature: None,
            },
            keys: KeyDispatcher::new(KeyPlatform::Linux),
            log: vec![],
            heads: vec![],
            labels: vec![],
            close: vec![],
            mapped: None,
        };
        app.receive(json!({"id":epoch.get(),"result":{"capabilities":{"textDocumentSync":2,"definitionProvider":true,"declarationProvider":true,"implementationProvider":true,"typeDefinitionProvider":true,"referencesProvider":true,"renameProvider":true,"signatureHelpProvider":{}}}}));
        app.drain();
        let pos = json!({"line":0,"character":0});
        app.receive(json!({"method":"textDocument/publishDiagnostics","params":{"uri":URI,"diagnostics":[{"message":"local","range":{"start":pos,"end":pos}}]}}));
        let count = diagnostic_count(app.file.view.state()).unwrap();
        println!(
            "bundle={} {}",
            if legacy { "legacy" } else { "current" },
            json!({"diagnosticCapability":caps,"diagnostics":count})
        );
        let map = app.session.client().with_workspace(|ws| ws.mapping());
        app.file
            .view
            .dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                    range: 0..0,
                    insert: TextInput::Units(&[120]),
                }])),
                ..Default::default()
            }])
            .unwrap();
        app.mapped = app.session.client().with_workspace(|ws| {
            map.map_position(
                ws,
                URI,
                Position {
                    line: 0,
                    character: 1,
                },
                Assoc::Before,
                MapMode::Simple,
            )
            .unwrap()
        });
        app
    }
    fn receive(&mut self, mut msg: Value) {
        msg["jsonrpc"] = json!("2.0");
        self.session
            .receive(self.epoch, msg.to_string().as_bytes(), &mut self.file)
            .unwrap();
    }
    fn drain(&mut self) {
        while let SessionPoll::Send(body) = self.session.poll(&self.file).unwrap() {
            let m: Value = serde_json::from_str(&body).unwrap();
            if m["id"].is_null() {
                continue;
            }
            let method = m["method"]
                .as_str()
                .unwrap()
                .strip_prefix("textDocument/")
                .unwrap();
            self.log.push(method.to_owned());
            let location = |n| json!({"uri":URI,"range":{"start":{"line":0,"character":n},"end":{"line":0,"character":n+1}}});
            let jump = [
                "definition",
                "declaration",
                "implementation",
                "typeDefinition",
            ]
            .iter()
            .position(|&j| j == method);
            let result = if let Some(i) = jump {
                json!([location(i + 1), location(0)])
            } else {
                match method {
                    "formatting" => Value::Null,
                    "rename" => {
                        assert_eq!(m["params"]["newName"], "fresh");
                        Value::Null
                    }
                    "references" => json!([location(0)]),
                    "signatureHelp" => json!({"signatures":[{"label":"a"},{"label":"b"}]}),
                    _ => panic!("unexpected method"),
                }
            };
            self.receive(json!({"id":m["id"],"result":result}));
            if jump.is_some() {
                self.heads
                    .push(self.file.view.state().selection().main().head());
            }
        }
    }
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let id = self.file.id.clone();
        match k.key.as_str() {
            "f1" => {
                *self = Self::new(w, cx, false);
            }
            "f4" | "f5" | "f6" => {
                let cmd = match k.key.as_str() {
                    "f4" => Cmd::JumpToDeclaration,
                    "f5" => Cmd::JumpToImplementation,
                    _ => Cmd::JumpToTypeDefinition,
                };
                assert!(self.session.run_stock(&id, cmd, 1, &mut self.file).unwrap());
            }
            "enter" => {
                let dialog = get_dialog(&self.file.view, &units("cm-lsp-rename-panel")).unwrap();
                assert!(
                    self.session
                        .finish_rename(&id, dialog.id(), Some(units("fresh")), &mut self.file)
                        .unwrap()
                );
            }
            "f10" => {
                println!(
                    "commands={}",
                    json!({"log":self.log,"mapped":self.mapped,"heads":self.heads,"close":self.close,"labels":self.labels})
                );
                cx.quit();
                return;
            }
            raw => {
                let name = match raw {
                    "f12" => "F12",
                    "f2" => "F2",
                    "space" => " ",
                    "up" => "ArrowUp",
                    "down" => "ArrowDown",
                    "escape" => "Escape",
                    "f" | "F" => "f",
                    _ => return,
                };
                let m = k.modifiers;
                let event = KeyEvent::new(
                    name,
                    KeyModifiers {
                        control: m.control,
                        shift: m.shift,
                        alt: m.alt,
                        meta: m.platform,
                    },
                );
                let state = self.file.view.state().clone();
                let result = self
                    .keys
                    .dispatch(&state, "editor", event, Duration::ZERO, |cmd| {
                        self.session
                            .run_stock(&id, *cmd, 1, &mut self.file)
                            .unwrap()
                    })
                    .unwrap();
                if name == "Escape" {
                    self.close.push(result.handled);
                } else {
                    assert!(result.handled, "unhandled {name}");
                }
            }
        }
        self.drain();
        if let Some(sig) = &self.file.signature {
            self.labels
                .push(String::from_utf16(&sig.signature().label).unwrap());
        }
        cx.notify();
    }
}
impl Render for Commands {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.file.view.state();
        let head = state.selection().main().head();
        let prompt = get_dialog(&self.file.view, &units("cm-lsp-rename-panel"))
            .map(|d| String::from_utf16(&d.config().label).unwrap());
        div()
            .size_full()
            .bg(rgb(0xffffff))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(format!(
                "{} [{head}]",
                String::from_utf16(&state.text().to_units()).unwrap()
            ))
            .children(prompt)
            .children(self.labels.last().cloned())
            .child(
                div()
                    .absolute()
                    .top(px(6.))
                    .left(px(6.))
                    .size(px(4.))
                    .bg(rgb(0xc83400)),
            )
    }
}
