use std::time::{Duration, Instant};

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Text, Transaction,
    lsp::{
        DocumentWorkspace,
        features::{Documentation, hover_request, hover_tooltips},
        language_server_extensions, language_server_support,
    },
    view::tooltips::{HoverPointer, HoverSession, HoverSide, HoverTarget, active_tooltips},
};
use serde_json::json;

#[test]
fn both_bundles_supply_the_default_hover_delay() {
    let mut workspace = DocumentWorkspace::default();
    let (legacy, _) =
        language_server_support(&mut workspace, "file:///probe.rs", "rust", Text::new("x"))
            .unwrap();
    for bundle in [legacy, language_server_extensions()] {
        let source = bundle.hover_tooltips();
        let state =
            EditorState::create_from_text(Text::new("x"), None, source.extension()).unwrap();
        let mut session = HoverSession::default();
        let now = Instant::now();
        session.pointer_move(&state, now, HoverPointer::default());
        assert_eq!(
            session.next_deadline(),
            Some(now + Duration::from_millis(300))
        );
    }
}

#[test]
fn lsp_hover_keeps_literal_reply_for_selection_only_and_hides_on_any_edit() {
    let source = hover_tooltips(Duration::from_millis(120));
    let text = Text::new("🦀alpha");
    let mut state = EditorState::create_from_text(text.clone(), None, source.extension()).unwrap();
    let uri = "file:///probe.rs";
    let mut workspace = DocumentWorkspace::default();
    workspace.open_file(uri, "rust", text).unwrap();
    let now = Instant::now();
    let mut session = HoverSession::default();
    let target = HoverTarget {
        pos: 6,
        side: HoverSide::After,
    };
    session.pointer_move(
        &state,
        now,
        HoverPointer {
            position: Some(6),
            range_position: Some(6),
            over_tooltip: false,
        },
    );
    assert!(
        session
            .poll(&state, now + Duration::from_millis(119), Some(target))
            .is_empty()
    );
    let [request]: [_; 1] = session
        .poll(&state, now + Duration::from_millis(120), Some(target))
        .try_into()
        .unwrap();
    assert_eq!(request.source, source.id());
    let feature = hover_request(&workspace, uri, request.target.pos).unwrap();
    assert_eq!(feature.params()["position"]["character"], 4);
    let hover = feature
        .resolve(
            &workspace,
            &json!({
                "range":{"start":{"line":0,"character":2},"end":{"line":0,"character":7}},
                "contents":{"kind":"plaintext","value":"alpha <literal>"}
            }),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        hover.contents,
        [Documentation::PlainText("alpha <literal>".into())]
    );
    let tip = hover.tooltip();
    assert_eq!(
        (tip.pos, tip.end, tip.above, tip.arrow),
        (4, Some(9), true, false)
    );
    let show = session
        .complete(&state, request, vec![tip.clone()])
        .unwrap();
    state
        .update(Transaction::default().with_effects([show]))
        .unwrap();
    state
        .update(Transaction::default().with_selection(EditorSelection::single(4, 4)))
        .unwrap();
    assert_eq!(source.active(&state).unwrap().tooltips(), &[tip]);
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(0..0, "x")).unwrap(),
        ))
        .unwrap();
    assert!(active_tooltips(&state).is_empty());
}
