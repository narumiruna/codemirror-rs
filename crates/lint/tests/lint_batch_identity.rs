//! Replay cumulative provider publications from @codemirror/lint 6.9.8.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use codemirror_lint::{
    Action, Diagnostic, LintConfig, LintSession, LintSource, LintState, Severity,
    for_each_diagnostic, force_linting, linter, run_action, set_diagnostics,
};
use codemirror_state::{AnnotationType, EditorState, Extension, Transaction};

#[test]
fn cumulative_provider_publications_keep_diagnostic_handles_live() {
    let applied_range = AnnotationType::<String>::new();
    let mut first = Diagnostic::new(3..7, Severity::Warning, "first");
    first.actions.push(Action::new("Fix", {
        let applied_range = applied_range.clone();
        move |_, range| {
            Ok(Transaction::default()
                .with_annotation(applied_range.of(format!("{}..{}", range.start, range.end))))
        }
    }));
    let second = Diagnostic::new(0..2, Severity::Error, "second");
    let config = LintConfig {
        delay: Some(Duration::from_secs(10)),
        auto_panel: true,
        ..Default::default()
    };
    let mut state = EditorState::with_extensions(
        "é word",
        Extension::group((0..2).map(|_| linter(Some(LintSource::new(|_| vec![])), config.clone()))),
    )
    .unwrap();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let mut session = LintSession::new(&state, now);
    let (mut batch, futures) = force_linting(&mut session, &state, now).unwrap();
    assert_eq!(futures.len(), 2);
    let mut rows = Vec::new();
    let mut record = |step, state: &EditorState, retained: Option<&Arc<Diagnostic>>, action| {
        let lint = LintState::get(state).unwrap();
        let selected = lint
            .selected()
            .filter(|_| lint.panel_open())
            .map_or("-", |row| row.diagnostic.message.as_str());
        let mut contains_original = false;
        let mut ranges = Vec::new();
        for_each_diagnostic(state, |row| {
            contains_original |= retained.is_some_and(|old| Arc::ptr_eq(old, &row.diagnostic));
            ranges.push(format!(
                "{}:{}..{}",
                row.diagnostic.message, row.range.start, row.range.end
            ));
        });
        let row_retained = retained.is_some_and(|old| {
            lint.panel_diagnostics()
                .iter()
                .any(|row| Arc::ptr_eq(old, row))
        });
        let applied = retained
            .filter(|_| action)
            .and_then(|old| run_action(state, old, 0).unwrap())
            .and_then(|tr| tr.annotation(&applied_range).cloned());
        rows.push(format!(
            "{step}\t{}\t{selected}\t{}\t{}\t{}",
            if ranges.is_empty() {
                "-".to_owned()
            } else {
                ranges.join(",")
            },
            u8::from(contains_original),
            u8::from(row_retained),
            applied.as_deref().unwrap_or("-"),
        ));
    };
    assert!(
        batch
            .complete(0, Ok(vec![first.clone()]), now)
            .unwrap()
            .is_none()
    );
    record("waiting", &state, None, false);
    state.update(batch.take_due(at(210)).unwrap()).unwrap();
    let retained = LintState::get(&state)
        .unwrap()
        .panel_diagnostics()
        .remove(0);
    record("partial", &state, Some(&retained), false);
    state
        .update(
            batch
                .complete(1, Ok(vec![second.clone()]), at(210))
                .unwrap()
                .unwrap(),
        )
        .unwrap();
    record("complete", &state, Some(&retained), true);
    state
        .update(Transaction::new(state.changes([(0..0, "!")]).unwrap()))
        .unwrap();
    record("mapped", &state, Some(&retained), true);
    first.range = 4..8;
    let mut second = second;
    second.range = 1..3;
    state.update(set_diagnostics(vec![first, second])).unwrap();
    record("replacement", &state, Some(&retained), true);

    let expected = include_str!("fixtures/lint_batch_identity.tsv");
    assert_eq!(rows.len(), expected.lines().count());
    for (actual, expected) in rows.iter().zip(expected.lines()) {
        assert_eq!(actual, expected);
    }
}
