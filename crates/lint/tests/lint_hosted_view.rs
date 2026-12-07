//! View-owned idle scheduling must not substitute the document bounds for the
//! viewport. Dispatch from a button must resume against the *filtered* state.
use std::{
    sync::Arc,
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

use codemirror_lint::lint::{
    Severity,
    utf16::batch::{
        Action, ActionHost, Diagnostic, SET_DIAGNOSTICS_EFFECT,
        gutter::{lint_gutter, plan_lint_gutter_tooltip_at},
        providers::{LintConfig, LintSource, force_linting, lint_wait_time, linter, poll_linting},
        set_diagnostics,
    },
};
use codemirror_state::{
    EditError,
    utf16::{
        CandidateFilterResult, Change, ChangeSet, EditorSelection, EditorState, Extension,
        StateConfig, TextInput, TransactionPlan,
    },
};
use codemirror_view::view::utf16::{EditorView, Viewport};

#[test]
fn scheduled_source_reads_current_disjoint_unit_ranges() {
    let lint = linter(
        Some(LintSource::with_view(|v| {
            v.viewport()
                .visible_ranges()
                .iter()
                .map(|r| Arc::new(Diagnostic::new(r.clone(), Severity::Info, vec![])))
                .collect()
        })),
        LintConfig {
            delay: Some(Duration::from_millis(500)),
            needs_refresh: Some(Arc::new(|u| {
                u.view_update.is_some_and(|v| v.viewport_changed())
            })),
        },
    );
    let mut view = EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&[0xd83d, 0xde00, 65, 66, 67]),
            EditorSelection::single(0, 0),
            lint,
        )
        .unwrap(),
    );
    let _initial = force_linting(&mut view).unwrap().unwrap();
    assert!(force_linting(&mut view).unwrap().is_none());
    view.set_viewport(Viewport::new(view.state().text(), 1..5, [1..2, 4..5]).unwrap())
        .unwrap();
    let now = Instant::now();
    let due = now + lint_wait_time(&view, now).unwrap();
    assert!(poll_linting(&mut view, now).unwrap().is_none());
    let (_, mut jobs) = poll_linting(&mut view, due).unwrap().unwrap();
    let Poll::Ready(Ok(rows)) = jobs[0]
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("expected immediate source")
    };
    assert_eq!(
        rows.iter().map(|r| r.range.clone()).collect::<Vec<_>>(),
        [1..2, 4..5]
    );
}

struct Host(EditorView);
impl ActionHost for Host {
    fn view(&self) -> &EditorView {
        &self.0
    }
    fn dispatch(&mut self, tr: TransactionPlan) -> Result<(), EditError> {
        self.0.dispatch(&[tr.as_spec()])?;
        Ok(())
    }
    fn focus(&mut self) {
        self.0.set_focus(true).unwrap();
    }
}

#[test]
fn bare_gutter_publication_displays_a_button_but_cannot_resolve_its_body_range() {
    let mut host = Host(EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&[97]),
            EditorSelection::single(0, 0),
            lint_gutter(None),
        )
        .unwrap(),
    ));
    let mut row = Diagnostic::new(0..1, Severity::Warning, vec![]);
    row.actions
        .push(Action::with_view(vec![70], |_, _| unreachable!()));
    let mut tr = TransactionPlan::new(ChangeSet::of(1, []).unwrap());
    tr.effects
        .push(SET_DIAGNOSTICS_EFFECT.of(vec![Arc::new(row)]));
    host.dispatch(tr).unwrap();
    let mut tip = plan_lint_gutter_tooltip_at(host.view().state(), 0)
        .unwrap()
        .unwrap();
    assert_eq!(
        tip.run_action(&mut host, 0, 0, Instant::now()),
        Err(EditError::Configuration(
            codemirror_state::ConfigurationError::MissingField
        ))
    );
}

#[test]
fn gutter_binding_uses_mapped_range_and_accepts_each_dispatch_before_resuming() {
    let config = StateConfig::default()
        .with_read_only(true)
        .with_candidate_filter(|tr| {
            if tr.plan().scroll_into_view {
                Ok(CandidateFilterResult::Replace(TransactionPlan::new(
                    ChangeSet::of(tr.start().text().len(), [])?,
                )))
            } else {
                Ok(CandidateFilterResult::Keep)
            }
        });
    let mut host = Host(EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&[65, 66, 67]),
            EditorSelection::single(0, 0),
            Extension::group([config.into(), lint_gutter(None)]),
        )
        .unwrap(),
    ));
    let mut row = Diagnostic::new(1..2, Severity::Warning, vec![]);
    row.actions.push(Action::with_view(vec![70], |h, live| {
        assert_eq!(live, 2..3);
        let state = h.view().state();
        let mut tr = TransactionPlan::new(ChangeSet::of(
            state.text().len(),
            [Change::new(live.clone(), state.to_text(&[33, 33])?)],
        )?);
        tr.scroll_into_view = true;
        h.dispatch(tr)?;
        // The filter removed the edit. Do not anticipate its proposed length.
        assert_eq!(h.view().state().text().len(), 4);
        let mut tr = TransactionPlan::new(ChangeSet::of(4, [])?);
        tr.selection = Some(EditorSelection::single(live.end, live.start));
        h.dispatch(tr)?;
        h.focus();
        Ok(())
    }));
    host.dispatch(set_diagnostics(host.view().state(), vec![Arc::new(row)]).unwrap())
        .unwrap();
    let mut tip = plan_lint_gutter_tooltip_at(host.view().state(), 0)
        .unwrap()
        .unwrap();
    host.dispatch(TransactionPlan::new(
        ChangeSet::of(
            3,
            [Change::new(
                0..0,
                host.view().state().to_text(&[88]).unwrap(),
            )],
        )
        .unwrap(),
    ))
    .unwrap();
    let now = Instant::now();
    assert!(tip.run_action(&mut host, 0, 0, now).unwrap());
    assert_eq!(
        host.view().state().selection(),
        &EditorSelection::single(3, 2)
    );
    assert!(!tip.run_action(&mut host, 0, 0, now).unwrap());
    host.dispatch(set_diagnostics(host.view().state(), vec![]).unwrap())
        .unwrap();
    assert!(
        !tip.run_action(&mut host, 0, 0, now + Duration::from_secs(1))
            .unwrap()
    );
}
