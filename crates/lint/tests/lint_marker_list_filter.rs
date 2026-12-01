//! Replay markerFilter on cumulative publications from @codemirror/lint 6.9.8.

use std::{
    future::pending,
    sync::Arc,
    time::{Duration, Instant},
};

use codemirror_lint::{
    Action, Diagnostic, LintConfig, LintSession, LintSource, LintState, Severity,
    for_each_diagnostic, force_linting, linter, marker_list_filter, run_action, set_diagnostics,
};
use codemirror_state::{AnnotationType, EditorState, Extension, Transaction};

#[test]
fn filtering_the_marker_list_keeps_retained_rows_and_actions_live() {
    let applied = AnnotationType::<String>::new();
    let mut first = Diagnostic::new(0..2, Severity::Warning, "first");
    first.actions.push(Action::new("Fix", {
        let applied = applied.clone();
        move |_, range| {
            Ok(Transaction::default()
                .with_annotation(applied.of(format!("{}..{}", range.start, range.end))))
        }
    }));
    let hidden = Diagnostic::new(0..2, Severity::Error, "hidden");
    let later = Diagnostic::new(0..2, Severity::Hint, "later");
    let mut state = EditorState::with_extensions(
        "word",
        Extension::group(
            (0..2)
                .map(|_| {
                    linter(
                        Some(LintSource::asynchronous(|_| pending())),
                        LintConfig {
                            auto_panel: true,
                            delay: Some(Duration::from_secs(10)),
                            ..Default::default()
                        },
                    )
                })
                .chain([marker_list_filter(|mut diagnostics, _| {
                    diagnostics.retain(|d| d.message != "hidden");
                    diagnostics.reverse();
                    diagnostics
                })]),
        ),
    )
    .unwrap();
    let now = Instant::now();
    let mut session = LintSession::new(&state, now);
    let (mut batch, futures) = force_linting(&mut session, &state, now).unwrap();
    assert_eq!(futures.len(), 2);
    assert!(
        batch
            .complete(0, Ok(vec![first.clone(), hidden.clone()]), now)
            .unwrap()
            .is_none()
    );
    let partial_at = now + Duration::from_millis(210);
    state.update(batch.take_due(partial_at).unwrap()).unwrap();
    let retained = LintState::get(&state)
        .unwrap()
        .panel_diagnostics()
        .remove(0);

    let record = |step, state: &EditorState, click: bool| {
        let lint = LintState::get(state).unwrap();
        assert!(lint.panel_open());
        let rows = lint.panel_diagnostics();
        let mut original = false;
        let mut diagnostics = Vec::new();
        for_each_diagnostic(state, |row| {
            original |= Arc::ptr_eq(&row.diagnostic, &retained);
            diagnostics.push(row.diagnostic.message.clone());
        });
        let has_retained = click && rows.iter().any(|row| Arc::ptr_eq(row, &retained));
        let action = click
            .then(|| run_action(state, &retained, 0).unwrap())
            .flatten()
            .and_then(|tr| tr.annotation(&applied).cloned());
        format!(
            "{step}\t{}\t{}\t{}\t{}\t{}\t{}",
            diagnostics.join(","),
            rows.iter()
                .map(|row| row.message.as_str())
                .collect::<Vec<_>>()
                .join(","),
            lint.selected().unwrap().diagnostic.message,
            u8::from(original),
            u8::from(has_retained),
            action.as_deref().unwrap_or("-"),
        )
    };
    let partial = record("partial", &state, false);
    state
        .update(
            batch
                .complete(1, Ok(vec![later.clone()]), partial_at)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
    let complete = record("complete", &state, true);
    state
        .update(set_diagnostics(vec![first, hidden, later]))
        .unwrap();
    let replace = record("replace", &state, true);
    let expected = include_str!("fixtures/lint_marker_list_filter.tsv");
    assert_eq!(
        [partial, complete, replace],
        expected.lines().collect::<Vec<_>>()[..]
    );
}
