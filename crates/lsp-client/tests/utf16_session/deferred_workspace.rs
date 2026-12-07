use super::*;
use codemirror_lsp_client::utf16_session::{DisplayRequest, FileRequest, WorkspaceRequest};

fn peer() -> Peer {
    let mut p = Peer::new();
    p.host.workspace_calls = Some(Default::default());
    p.ready();
    p
}
fn file(p: &mut Peer) -> FileRequest {
    let WorkspaceRequest::File(call) = p.host.workspace_requests().unwrap().pop_front().unwrap()
    else {
        panic!("expected preview")
    };
    call
}
fn display(p: &mut Peer) -> DisplayRequest {
    let WorkspaceRequest::Display(call) = p.host.workspace_requests().unwrap().pop_front().unwrap()
    else {
        panic!("expected display")
    };
    call
}
fn jump(p: &mut Peer, uri: &str) -> DisplayRequest {
    let id = p.request(
        SessionCommand::Navigate(Utf16NavigationKind::Definition),
        "textDocument/definition",
    );
    let result = location(uri, 1, 2).to_string();
    assert!(matches!(p.reply(id,&result),SessionDelivery::WorkspacePending{id:i} if i.get()==id));
    assert_eq!(p.reply(id, &result), SessionDelivery::Ignored);
    let r = display(p);
    assert_eq!(r.rpc_id().unwrap().get(), id);
    assert_eq!(r.uri(), uri);
    r
}
const DENIED: &str = "file:///denied";

#[test]
fn deferred_preview_joins_by_slot_not_uri_or_arrival_and_maps_through_edits() {
    let mut p = peer();
    let id = p.request(SessionCommand::References, "textDocument/references");
    let batch = json!([
        location(workspace::LAZY, 0, 2),
        location(DENIED, 0, 1),
        location(workspace::LAZY, 3, 5),
        location(A, 0, 1)
    ]);
    assert!(matches!(
        p.reply(id, &batch.to_string()),
        SessionDelivery::WorkspacePending { .. }
    ));
    let (first, denied, third, source) = (file(&mut p), file(&mut p), file(&mut p), file(&mut p));
    assert_ne!(first.id(), third.id());
    assert!(!p.host.retained.contains_key(workspace::LAZY));
    let a = p.session.client().document_id(&p.host.views[A]).unwrap();
    assert!(matches!(
        source
            .complete(&p.session, &mut p.host, |_, _, _| Some(a.clone()))
            .unwrap(),
        SessionDelivery::WorkspacePending { .. }
    ));
    third
        .complete(&p.session, &mut p.host, Utf16SessionHost::request_file)
        .unwrap();
    let target = p.host.retained[workspace::LAZY].id().clone();
    p.host.mount(p.session.client(), workspace::LAZY);
    p.host.edit(workspace::LAZY, 0, &[43]);
    p.at(4000); // RPC has settled. Its timeout is not a host promise deadline.
    p.session.tick().unwrap();
    assert!(get_reference_panel_utf16(&p.host.views[A]).is_none());
    assert_eq!(denied.uri(), DENIED);
    denied
        .complete(&p.session, &mut p.host, |_, _, _| Some(a))
        .unwrap(); // wrong URI grants nothing
    assert!(applied(
        first
            .complete(&p.session, &mut p.host, |_, _, _| Some(target))
            .unwrap()
    ));
    let rows = get_reference_panel_utf16(&p.host.views[A])
        .unwrap()
        .entries();
    assert_eq!(
        rows.iter()
            .map(|r| r.preview.as_ref().unwrap().draft_range.clone())
            .collect::<Vec<_>>(),
        [1..3, 4..6, 0..1]
    );
    assert!(p.host.displayed.is_empty());
    assert!(
        p.session
            .client()
            .with_workspace(|ws| ws.file_by_uri(DENIED).is_none())
    );
}

#[test]
fn preview_approved_before_join_does_not_use_a_reopened_file_or_replaced_source() {
    let mut p = peer();
    p.host.retain(p.session.client(), B, "bb");
    p.send("textDocument/didOpen");
    for replace_source in [false, true] {
        let id = p.request(SessionCommand::References, "textDocument/references");
        p.reply(
            id,
            &json!([location(B, 0, 1), location(A, 0, 1)]).to_string(),
        );
        let (b, a) = (file(&mut p), file(&mut p));
        b.complete(&p.session, &mut p.host, Utf16SessionHost::request_file)
            .unwrap();
        p.session
            .client()
            .close_document(&p.host.retained[B])
            .unwrap();
        p.host.retain(p.session.client(), B, "bb");
        p.send("textDocument/didClose");
        p.send("textDocument/didOpen");
        if replace_source {
            p.host
                .open(p.session.client(), A, &[97, 98, 99], Extension::group([]));
        }
        let a_id = p.session.client().document_id(&p.host.views[A]).unwrap();
        assert_eq!(
            applied(
                a.complete(&p.session, &mut p.host, |_, _, _| {
                    assert!(!replace_source);
                    Some(a_id)
                })
                .unwrap()
            ),
            !replace_source
        );
        let panel = get_reference_panel_utf16(&p.host.views[A]);
        if replace_source {
            assert!(panel.is_none());
        } else {
            assert_eq!(panel.unwrap().entries()[0].uri, A);
            assert_eq!(panel.unwrap().entries().len(), 1);
        }
    }
}

#[test]
fn deferred_preview_does_not_register_data_after_reconnect_or_adopt_a_callback_reopen() {
    let mut p = peer();
    let preview = |p: &mut Peer| {
        let id = p.request(SessionCommand::References, "textDocument/references");
        p.reply(id, &json!([location(B, 0, 1)]).to_string());
        file(p)
    };
    let old = preview(&mut p);
    (p.epoch, _) = p.session.connect(Default::default()).unwrap();
    p.ready();
    assert_eq!(
        old.complete(&p.session, &mut p.host, |_, _, _| panic!(
            "stale registration"
        ))
        .unwrap(),
        SessionDelivery::Ignored
    );
    let current = preview(&mut p);
    assert!(!applied(
        current
            .complete(&p.session, &mut p.host, |h, uri, c| {
                h.retain(c, uri, "first");
                c.close_document(&h.retained[uri]).unwrap();
                h.retain(c, uri, "second");
                Some(h.retained[uri].id().clone())
            })
            .unwrap()
    ));
    assert!(get_reference_panel_utf16(&p.host.views[A]).is_none());
}

#[test]
fn display_checks_epoch_source_target_and_host_result_before_dispatch() {
    let mut p = peer();
    let first = jump(&mut p, B);
    let second = jump(&mut p, DENIED);
    assert_ne!(first.id(), second.id());
    assert!(
        !second
            .complete(&p.session, &mut p.host, |h, _, _| h.views.get_mut(A))
            .unwrap()
    );
    // B was cold at both RPC and host admission. An intervening close invalidates it.
    p.host.retain(p.session.client(), B, "old");
    p.session
        .client()
        .close_document(&p.host.retained[B])
        .unwrap();
    p.host.retain(p.session.client(), B, "new");
    assert!(
        !first
            .complete(&p.session, &mut p.host, |_, _, _| panic!("reopened target"))
            .unwrap()
    );
    p.send("textDocument/didOpen");
    p.send("textDocument/didClose");
    p.send("textDocument/didOpen");
    let old = jump(&mut p, B);
    p.host
        .open(p.session.client(), A, &[97, 98], Extension::group([]));
    assert!(
        !old.complete(&p.session, &mut p.host, |_, _, _| panic!("old source"))
            .unwrap()
    );
    p.send("textDocument/didClose");
    p.send("textDocument/didOpen");
    let old = jump(&mut p, B);
    (p.epoch, _) = p.session.connect(Default::default()).unwrap();
    assert!(
        !old.complete(&p.session, &mut p.host, |_, _, _| panic!("old transport"))
            .unwrap()
    );
}

#[test]
fn replaced_panel_cannot_display_but_an_independent_jump_can_use_a_new_view_of_same_file() {
    let mut p = peer();
    p.host.retain(p.session.client(), B, "abc");
    p.send("textDocument/didOpen");
    let source = p.session.client().document_id(&p.host.views[A]).unwrap();
    let target = p.host.retained[B].id().clone();
    let panel = |p: &mut Peer| {
        let id = p.request(SessionCommand::References, "textDocument/references");
        p.reply(id, &json!([location(B, 1, 2)]).to_string());
        assert!(applied(
            file(p)
                .complete(&p.session, &mut p.host, |_, _, _| Some(target.clone()))
                .unwrap()
        ));
    };
    panel(&mut p);
    assert!(p.session.activate_reference(&source, &mut p.host).unwrap());
    let row = display(&mut p);
    let nav = jump(&mut p, B);
    panel(&mut p);
    p.host.mount(p.session.client(), B);
    p.host.edit(B, 0, &[43]);
    p.host.mount(p.session.client(), B);
    assert!(
        nav.complete(&p.session, &mut p.host, Utf16SessionHost::display)
            .unwrap()
    );
    assert_eq!(p.host.views[B].state().selection().main().head(), 2);
    assert!(
        !row.complete(&p.session, &mut p.host, |_, _, _| panic!("obsolete row"))
            .unwrap()
    );
}
