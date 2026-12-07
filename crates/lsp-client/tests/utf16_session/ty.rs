//! A real server with a fresh empty workspace; never load or run the edited program.
use super::events::type_units;
use super::*;
use codemirror_autocomplete::autocomplete::utf16::{ViewCompletions, autocompletion};
use codemirror_lsp_client::{
    Utf16DocumentId, language_server_extensions,
    signature::Utf16SignatureEffect,
    transport::{MessageStdio, Program},
    utf16_session::{SessionCompletionSource, SessionOverlay},
};
use codemirror_state::utf16::APPEND_CONFIG;

struct LocalEditor {
    view: EditorView,
    id: Utf16DocumentId,
    signature: Option<String>,
}
impl Utf16SessionHost for LocalEditor {
    fn overlay_allowed(&self, id: &Utf16DocumentId, token: u64) -> bool {
        token == 1 && id.same_lifetime(&self.id)
    }
    fn view(&self, uri: &str) -> Option<&EditorView> {
        (uri == self.id.uri()).then_some(&self.view)
    }
    fn authorize_updates(&mut self, _: &[&str]) -> Option<Vec<&mut EditorView>> {
        None
    }
    fn display(&mut self, _: &str, _: &Utf16LspClient) -> Option<&mut EditorView> {
        None
    }
    fn present_overlay(
        &mut self,
        id: &Utf16DocumentId,
        token: u64,
        result: SessionOverlay,
    ) -> bool {
        if self.overlay_allowed(id, token)
            && let SessionOverlay::Signature(Utf16SignatureEffect::Show(plan)) = result
        {
            self.signature = Some(String::from_utf16(&plan.signature().label).unwrap());
            true
        } else {
            false
        }
    }
}

#[test]
#[ignore = "requires TY set to the path of the trusted ty 0.0.109 executable"]
fn ordinary_input_queries_local_ty_for_signatures_and_completions() {
    let exe = std::fs::canonicalize(std::env::var_os("TY").expect("set TY")).unwrap();
    let version = std::process::Command::new(&exe)
        .arg("--version")
        .output()
        .unwrap();
    assert!(version.status.success());
    assert_eq!(
        std::str::from_utf8(&version.stdout).unwrap().trim(),
        "ty 0.0.109"
    );
    let root =
        std::path::PathBuf::from(format!("/tmp/codemirror-ty-events-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    let workspace = format!("file://{}", root.display());
    let uri = format!("{workspace}/sample.py");
    let text = "def apricot(value: str) -> str:\n    return value\n\napricot";
    let units: Vec<_> = text.encode_utf16().collect();
    let mut session = Utf16Session::default();
    let mut view = EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(units.len(), units.len()),
            session.client().plugin(&uri, "python"),
        )
        .unwrap(),
    );
    let id = session.client().document_id(&view).unwrap();
    let source = SessionCompletionSource::new(id.clone());
    view.dispatch(&[TransactionSpec {
        effects: &[APPEND_CONFIG.of(Extension::group([source.extension(), autocompletion()]))],
        ..Default::default()
    }])
    .unwrap();
    let mut host = LocalEditor {
        view,
        id,
        signature: None,
    };
    let mut io = MessageStdio::spawn(&Program::new(exe).arg("server")).unwrap();
    let (epoch,body)=session.connect(json!({"rootUri":workspace,"workspaceFolders":[{"uri":workspace,"name":"fixture"}],"capabilities":language_server_extensions().client_capabilities()}).as_object().unwrap().clone()).unwrap();
    io.send(&body).unwrap();
    let mut methods = Vec::new();
    let mut typed_name = false;
    let mut wire_auto_import = false;
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(
            Instant::now() < until,
            "ty did not finish {methods:?} {:?}",
            host.signature
        );
        source.drive(&mut session, &mut host.view, 1).unwrap();
        while io.writable() {
            match session.poll(&host).unwrap() {
                SessionPoll::Send(body) => {
                    let v: Value = serde_json::from_str(&body).unwrap();
                    if let Some(m) = v["method"].as_str() {
                        methods.push(m.to_owned());
                    }
                    io.send(&body).unwrap();
                }
                SessionPoll::Idle => break,
                other => panic!("{other:?}"),
            }
        }
        if let Some(raw) = io.try_receive().unwrap() {
            let frame: Value = serde_json::from_slice(&raw).unwrap();
            if let Some(items) = frame["result"]["items"]
                .as_array()
                .or_else(|| frame["result"].as_array())
            {
                wire_auto_import |= items.iter().any(|item| {
                    item["insertText"] == "argparse"
                        && item["additionalTextEdits"].as_array().is_some_and(|edits| {
                            edits.iter().any(|e| {
                                e["newText"]
                                    .as_str()
                                    .is_some_and(|s| s.contains("import argparse"))
                            })
                        })
                });
            }
            match session.receive(epoch, &raw, &mut host).unwrap() {
                SessionDelivery::Ready => {
                    assert!(session.watch_signature(&host.id, 1, &host));
                    type_units(&mut host.view, &[40]);
                }
                SessionDelivery::Rejected { error, .. } => panic!("ty: {error:?}"),
                _ => {}
            }
        }
        if !typed_name && let Some(sig) = &host.signature {
            assert!(sig.contains("value"), "{sig}");
            type_units(&mut host.view, &[97, 112, 114]);
            typed_name = true;
        }
        let picker = &ViewCompletions::get(&host.view).unwrap().session;
        if typed_name
            && let Some(row) = picker.displayed_rows().iter().find(|r| {
                r.item.label
                    == "argparse (import argparse)"
                        .encode_utf16()
                        .collect::<Vec<_>>()
            })
        {
            assert!(wire_auto_import && row.item.apply.is_some());
            assert!(
                picker
                    .displayed_rows()
                    .iter()
                    .any(|r| r.item.label == "apricot".encode_utf16().collect::<Vec<_>>())
            );
            let pick = picker
                .accept_pointer(host.view.state(), row)
                .unwrap()
                .unwrap();
            let step = codemirror_view::view::utf16::TransactionStep::apply(pick).unwrap();
            host.view.update([step]).unwrap();
            assert_eq!(
                String::from_utf16(&host.view.state().text().to_units()).unwrap(),
                format!("import argparse\n{text}(argparse")
            );
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let relevant: Vec<_> = methods
        .iter()
        .filter(|m| m.starts_with("textDocument/"))
        .map(String::as_str)
        .collect();
    assert_eq!(
        relevant,
        [
            "textDocument/didOpen",
            "textDocument/didChange",
            "textDocument/signatureHelp",
            "textDocument/didChange",
            "textDocument/completion"
        ]
    );
    assert!(!root.join("sample.py").exists());
}
