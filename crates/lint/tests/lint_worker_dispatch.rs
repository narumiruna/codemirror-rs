use std::{
    sync::Arc,
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

use codemirror_lint::lint::{
    Severity,
    utf16::batch::{
        Diagnostic, SET_DIAGNOSTICS_EFFECT, diagnostic_count, for_each_diagnostic,
        providers::{LintConfig, LintSession, LintSource, linter},
    },
};
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, READ_ONLY, Text, TextInput,
    TransactionPlan,
};

#[test]
fn immediate_worker_dispatch_matches_the_pinned_public_effects() {
    let mut actual = Vec::new();
    for scenario in ["selection", "remove", "replace-equal"] {
        let rows = [
            Arc::new(Diagnostic::new(0..1, Severity::Warning, vec![65])),
            Arc::new(Diagnostic::new(1..2, Severity::Warning, vec![66])),
        ];
        let ext = Extension::group(std::iter::once(READ_ONLY.of(true)).chain(rows.iter().map(
            |d| {
                let d = d.clone();
                linter(
                    Some(LintSource::new(move |s| {
                        assert!(s.context().read_only().unwrap());
                        vec![d.clone()]
                    })),
                    LintConfig::default(),
                )
            },
        )));
        let mut state = EditorState::new_with_extensions(
            TextInput::Units(&[97, 98]),
            EditorSelection::single(0, 0),
            ext,
        )
        .unwrap();
        let now = Instant::now();
        let mut session = LintSession::new(&state, now).unwrap();
        let (mut batch, mut futures) = session.force(&state, now).unwrap().unwrap();
        assert!(session.force(&state, now).unwrap().is_none());
        assert_eq!(futures.len(), 2);
        let mut reply = |index: usize| match futures[index]
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(result) => result,
            Poll::Pending => panic!("ready source"),
        };
        if scenario == "selection" {
            state = state
                .update_specs(&[], Some(EditorSelection::single(1, 1)))
                .unwrap()
                .state;
        } else {
            let mut config = TransactionPlan::new(ChangeSet::of(2, []).unwrap());
            config.effects.push(READ_ONLY.of(true).reconfigure());
            state = config.apply(&state).unwrap().state;
        }
        if scenario == "replace-equal" {
            let replace = Change::new(0..1, Text::from_units(&[97]).unwrap());
            state = TransactionPlan::new(ChangeSet::of(2, [replace]).unwrap())
                .apply(&state)
                .unwrap()
                .state;
        }
        let id = |row: &Arc<Diagnostic>| rows.iter().position(|r| Arc::ptr_eq(row, r)).unwrap();
        assert!(
            batch
                .complete_for(&state, 1, reply(1), now)
                .unwrap()
                .is_none()
        );
        assert!(
            batch
                .take_due_for(&state, now + Duration::from_millis(199))
                .unwrap()
                .is_none()
        );
        let due = now + Duration::from_millis(200);
        for phase in ["partial", "complete"] {
            let plan = if phase == "partial" {
                batch.take_due_for(&state, due).unwrap()
            } else {
                batch.complete_for(&state, 0, reply(0), due).unwrap()
            };
            let mut published = "-".to_string();
            if let Some(plan) = plan {
                let payload = plan
                    .effects
                    .iter()
                    .find_map(|e| e.get(&SET_DIAGNOSTICS_EFFECT))
                    .expect("public effect");
                let ids = payload
                    .iter()
                    .map(|row| id(row).to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                published = format!(
                    "{ids}/{}/{}/{}/{}",
                    plan.effects.len(),
                    u8::from(!plan.changes.is_empty()),
                    u8::from(plan.selection.is_some()),
                    u8::from(plan.scroll_into_view)
                );
                state = plan.apply(&state).unwrap().state;
            }
            let mut seen = Vec::new();
            for_each_diagnostic(&state, |r, d| {
                seen.push(format!("{}:{}..{}", id(&d), r.start, r.end))
            })
            .unwrap();
            actual.push(format!(
                "{scenario}\t{phase}\t{published}\t{}\t{}",
                diagnostic_count(&state).unwrap(),
                if seen.is_empty() {
                    "-".into()
                } else {
                    seen.join(",")
                }
            ));
        }
    }
    assert_eq!(
        actual,
        include_str!("fixtures/lint_worker_dispatch.tsv")
            .lines()
            .collect::<Vec<_>>()
    );
}
