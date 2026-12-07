use std::time::{Duration, Instant};

use codemirror_lint::{
    Diagnostic, LintConfig, LintSession, LintSource, Severity, diagnostic_count, force_linting,
    linter, set_diagnostics_effect,
};
use codemirror_state::{EditorState, Extension, Transaction};

#[test]
fn only_a_current_whole_document_run_can_reinstall_lint() {
    let now = Instant::now();
    for (restricted, changed) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut state = EditorState::with_extensions(
            "ab",
            Extension::group(
                (0..2).map(|_| linter(Some(LintSource::new(|_| vec![])), LintConfig::default())),
            ),
        )
        .unwrap();
        let mut session = LintSession::new(&state, now);
        let (mut batch, _) = force_linting(&mut session, &state, now).unwrap();
        if restricted {
            batch.restrict_to(0..1);
        }
        state
            .update(Transaction::default().with_effects([Extension::default().reconfigure()]))
            .unwrap();
        if changed {
            state
                .update(Transaction::new(state.changes([(1..2, "c")]).unwrap()))
                .unwrap();
        }
        let diag = || Diagnostic::new(0..1, Severity::Warning, "review");
        assert!(
            batch
                .complete_for(&state, 1, Ok(vec![diag()]), now)
                .unwrap()
                .is_none()
        );
        let due = now + Duration::from_millis(200);
        for partial in [true, false] {
            let tr = if partial {
                batch.take_due_for(&state, due)
            } else {
                batch
                    .complete_for(&state, 0, Ok(vec![diag()]), due)
                    .unwrap()
            };
            if restricted || changed {
                assert!(tr.is_none());
                continue;
            }
            let tr = tr.unwrap();
            let rows = tr.effects()[0].get(set_diagnostics_effect()).unwrap();
            assert_eq!(rows.len(), if partial { 1 } else { 2 });
            assert_eq!(tr.effects().len(), if partial { 2 } else { 1 });
            state.update(tr).unwrap();
            assert_eq!(diagnostic_count(&state), 1);
        }
    }
}
