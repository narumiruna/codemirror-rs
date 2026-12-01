use std::time::{Duration, Instant};

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Transaction,
    lint::{
        Diagnostic, Severity, lint_hover_tooltip, plan_lint_navigation_hover, previous_diagnostic,
        set_diagnostics_for,
    },
    setup::{SetupHostAction, basic_setup},
    view::{
        keymap::{KeyEvent, KeyModifiers, KeyPlatform},
        tooltips::{HoverPointer, HoverSession},
    },
};

#[test]
fn basic_setup_requests_a_locked_lint_hover_after_f8() {
    let mut setup = basic_setup(EditorState::new("aéb céd"), KeyPlatform::Linux).unwrap();
    let diagnostics = set_diagnostics_for(
        setup.view().state(),
        vec![
            Diagnostic::new(1..3, Severity::Error, "first"),
            Diagnostic::new(6..8, Severity::Warning, "second"),
        ],
    );
    setup
        .view_mut()
        .update(diagnostics, (), |_| (None, ()))
        .unwrap();
    let result = setup
        .key_event_with(
            KeyEvent::new("F8", KeyModifiers::default()),
            Duration::ZERO,
            (),
            Default::default(),
        )
        .unwrap();
    assert!(result.key.handled);
    assert_eq!(
        setup.view().state().selection(),
        &EditorSelection::single(1, 3)
    );
    assert_eq!(
        result.host_action,
        Some(SetupHostAction::ActivateLintHover { from: 1, to: 3 })
    );
    let state = setup.view().state();
    let source = lint_hover_tooltip();
    assert!(source.active(state).unwrap().tooltips().is_empty());
    let mut session = HoverSession::default();
    let show = plan_lint_navigation_hover(state, &mut session, 1..3)
        .unwrap()
        .unwrap();
    setup.view_mut().update(show, (), |_| (None, ())).unwrap();
    let state = setup.view().state();
    let active = source.active(state).unwrap();
    assert!(active.is_locked());
    assert_eq!(
        (active.tooltips()[0].pos, active.tooltips()[0].end),
        (1, Some(3))
    );
    assert!(
        session
            .pointer_move(state, Instant::now(), HoverPointer::default())
            .is_empty()
    );
    assert!(
        include_str!("../host-probes/x11/browser-lint.txt")
            .lines()
            .any(|line| { line.starts_with("event=f8 ") && line.ends_with("hover=first") })
    );
    setup
        .view_mut()
        .update(
            Transaction::default().with_selection(EditorSelection::single(6, 8)),
            (),
            |_| (None, ()),
        )
        .unwrap();
    assert!(
        source
            .active(setup.view().state())
            .unwrap()
            .tooltips()
            .is_empty()
    );
}

#[test]
fn a_locked_previous_diagnostic_closes_after_an_edit_on_another_line() {
    let mut state = EditorState::new("aé\nend");
    state
        .update(set_diagnostics_for(
            &state,
            vec![Diagnostic::new(1..3, Severity::Error, "accent")],
        ))
        .unwrap();
    state
        .update(Transaction::default().with_selection(EditorSelection::single(7, 7)))
        .unwrap();
    let previous = previous_diagnostic(&state).unwrap();
    state.update(previous).unwrap();
    let mut session = HoverSession::default();
    let hover = plan_lint_navigation_hover(&state, &mut session, 1..3)
        .unwrap()
        .unwrap();
    state.update(hover).unwrap();
    assert!(lint_hover_tooltip().active(&state).unwrap().is_locked());
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(4..4, "!")).unwrap(),
        ))
        .unwrap();
    assert!(
        lint_hover_tooltip()
            .active(&state)
            .unwrap()
            .tooltips()
            .is_empty()
    );
}
