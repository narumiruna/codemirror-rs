use std::time::{Duration, Instant};

use codemirror_state::utf16::{
    EditorSelection, EditorState, Extension, Text, TextInput, TransactionSpec,
};
use codemirror_view::view::utf16::tooltips::{
    HoverOptions, HoverPointer, HoverSession, HoverSide, HoverTarget, Tooltip, hover_tooltip,
    hover_tooltip_with_time,
};

fn state(extensions: Extension) -> EditorState {
    let text = Text::from_lines(&[&[0xd83d, 0xde00, 0xd800]]).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        extensions,
    )
    .unwrap()
}

#[test]
fn requests_are_owned_by_a_session_source_and_invocation() {
    let source = hover_tooltip(HoverOptions {
        hide_on_change: false,
        hide_on: None,
    });
    let mut state = state(source.extension());
    let mut a = HoverSession::default();
    let mut b = HoverSession::default();
    let hit = HoverTarget {
        pos: 1,
        side: HoverSide::After,
    };
    let [old] = a
        .activate_hover(&state, hit, None, None)
        .try_into()
        .unwrap();
    let [foreign] = b
        .activate_hover(&state, hit, None, None)
        .try_into()
        .unwrap();
    assert!(a.defer(old));
    assert!(!a.defer(old));
    assert!(!a.defer(foreign));
    assert!(a.complete(&state, foreign, vec![Tooltip::new(1)]).is_none());
    let [new] = a
        .activate_hover(&state, hit, None, None)
        .try_into()
        .unwrap();
    assert!(a.defer(new));
    assert!(a.complete(&state, old, vec![Tooltip::new(1)]).is_none());
    assert!(a.complete(&state, new, vec![]).is_none());
    assert!(a.complete(&state, new, vec![Tooltip::new(1)]).is_none());

    let [gone] = a
        .activate_hover(&state, hit, None, None)
        .try_into()
        .unwrap();
    assert!(a.defer(gone));
    for config in [Extension::group([]), source.extension()] {
        state = state
            .prepare_transaction(&[TransactionSpec {
                effects: &[config.reconfigure()],
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        a.view_updated(&state, Instant::now());
    }
    assert!(a.next_deadline().is_none());
    assert!(a.complete(&state, gone, vec![Tooltip::new(1)]).is_none());
    assert!(
        a.activate_hover(&state, HoverTarget { pos: 4, ..hit }, None, None)
            .is_empty()
    );
    let [eof] = a
        .activate_hover(&state, HoverTarget { pos: 3, ..hit }, None, None)
        .try_into()
        .unwrap();
    assert_eq!(eof.target.pos, 3);
    assert!(a.complete(&state, eof, vec![Tooltip::new(3)]).is_some());
}

#[test]
fn an_overdue_poll_preserves_deadline_order_and_consumes_a_missed_hit() {
    let slow = hover_tooltip(HoverOptions::default());
    let fast = hover_tooltip_with_time(HoverOptions::default(), Duration::from_millis(10));
    let state = state(Extension::group([slow.extension(), fast.extension()]));
    let mut session = HoverSession::default();
    let epoch = Instant::now();
    session.pointer_move(&state, epoch, HoverPointer::default(), |_| unreachable!());
    let late = epoch + Duration::from_millis(400);
    let hit = HoverTarget {
        pos: 1,
        side: HoverSide::Before,
    };
    let fast_call = session.poll(&state, late, Some(hit)).unwrap();
    assert_eq!((fast_call.source, fast_call.target), (fast.id(), hit));
    assert!(session.complete(&state, fast_call, vec![]).is_none());
    assert!(
        session
            .poll(&state, late, Some(HoverTarget { pos: 4, ..hit }))
            .is_none()
    );
    assert!(session.next_deadline().is_none());
    assert!(session.poll(&state, late, Some(hit)).is_none());
}
