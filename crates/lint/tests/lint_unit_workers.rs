use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use codemirror_lint::lint::{
    Severity,
    utf16::batch::{
        Diagnostic, diagnostic_count, diagnostic_markers, extension, set_diagnostics,
        workers::{LintBatch, LintRun},
    },
};
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput, TransactionPlan,
};

fn configured_state() -> EditorState {
    let text = Text::from_lines(&[&[0xd83d, 0xde00, 97], &[0xdc01]]).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        extension(),
    )
    .unwrap()
}

fn diagnostic(unit: u16) -> Arc<Diagnostic> {
    Arc::new(Diagnostic::new(1..2, Severity::Warning, vec![unit]))
}

#[test]
fn unit_worker_batches_keep_identity_and_follow_the_completion_clock() {
    let state = configured_state();
    let run = LintRun::start(&state).unwrap().unwrap();
    assert_eq!(run.text().to_units(), [0xd83d, 0xde00, 97, 10, 0xdc01]);
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut batch = LintBatch::new(run.clone(), 3);
    let first = diagnostic(0xd800);
    let second = diagnostic(0xdc00);
    assert!(
        batch
            .complete(2, Ok(vec![first.clone()]), at(2))
            .unwrap()
            .is_none()
    );
    assert!(
        batch
            .complete(2, Ok(vec![diagnostic(120)]), at(170))
            .unwrap()
            .is_none()
    );
    assert!(batch.take_due(at(201)).is_none());
    let partial = batch
        .take_due(at(202))
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    let markers = diagnostic_markers(&partial).unwrap();
    assert!(Arc::ptr_eq(
        &markers.iter(0).next().unwrap().value.diagnostics()[0],
        &first
    ));
    assert!(
        batch
            .complete(0, Ok(vec![second.clone()]), at(210))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        batch
            .complete(1, Err("provider failure".into()), at(250))
            .unwrap_err(),
        "provider failure"
    );
    assert_eq!(batch.wait_time(at(300)), Some(Duration::from_millis(110)));
    assert!(batch.take_due(at(409)).is_none());
    let full = batch
        .take_due(at(410))
        .unwrap()
        .apply(&partial)
        .unwrap()
        .state;
    let markers = diagnostic_markers(&full).unwrap();
    let list = markers.iter(0).next().unwrap().value.diagnostics();
    assert_eq!(list.len(), 2);
    assert!(Arc::ptr_eq(&list[0], &first));
    assert!(Arc::ptr_eq(&list[1], &second));
    assert!(batch.take_due(at(411)).is_none());

    let mut all_ok = LintBatch::new(run, 2);
    assert!(
        all_ok
            .complete(1, Ok(vec![first]), at(1000))
            .unwrap()
            .is_none()
    );
    assert!(
        all_ok
            .complete(0, Ok(vec![second]), at(1001))
            .unwrap()
            .is_some()
    );
    assert_eq!(all_ok.wait_time(at(1002)), None);
}

#[test]
fn worker_results_cannot_replace_marks_in_a_different_revision() {
    let original = configured_state();
    let absent = EditorState::new(original.text().clone(), EditorSelection::single(0, 0)).unwrap();
    assert!(LintRun::start(&absent).unwrap().is_none());
    let first = diagnostic(0xd800);
    let initial = set_diagnostics(&original, vec![first.clone()])
        .unwrap()
        .apply(&original)
        .unwrap()
        .state;
    let run = LintRun::start(&initial).unwrap().unwrap();
    let clear = run.finish(Vec::new());
    let selected = initial
        .update_specs(&[], Some(EditorSelection::single(2, 1)))
        .unwrap()
        .state;
    assert_eq!(
        diagnostic_count(&clear.clone().apply(&selected).unwrap().state).unwrap(),
        0
    );

    let same_text = ChangeSet::of(
        initial.text().len(),
        [Change::new(2..3, Text::from_lines(&[&[97]]).unwrap())],
    )
    .unwrap();
    let mut clear_with_edit = clear.clone();
    clear_with_edit.changes = same_text.clone();
    let edited = clear_with_edit.apply(&initial).unwrap().state;
    assert_eq!(edited.text(), initial.text());
    let assert_retained = |state: &EditorState| {
        let markers = diagnostic_markers(state).unwrap();
        let marker = markers.iter(0).next().unwrap();
        assert!(Arc::ptr_eq(&marker.value.diagnostics()[0], &first));
    };
    assert_retained(&edited);
    assert_retained(&clear.clone().apply(&edited).unwrap().state);
    assert_retained(
        &run.finish(vec![diagnostic(0xdc00)])
            .apply(&edited)
            .unwrap()
            .state,
    );

    let mut config_plan = TransactionPlan::new(ChangeSet::of(initial.text().len(), []).unwrap());
    config_plan.effects.push(Extension::default().reconfigure());
    let detached = config_plan.apply(&initial).unwrap().state;
    let reinstalled = set_diagnostics(&detached, vec![first.clone()])
        .unwrap()
        .apply(&detached)
        .unwrap()
        .state;
    assert_retained(&clear.apply(&reinstalled).unwrap().state);
}
