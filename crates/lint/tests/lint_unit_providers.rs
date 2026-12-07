use std::{
    future::pending,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

use codemirror_lint::lint::{
    Severity,
    utf16::batch::{
        Diagnostic, diagnostic_count,
        gutter::{lint_gutter, lint_gutter_markers},
        hover::lint_tooltip_at,
        panel::{auto_panel, lint_panel_open, lint_panel_selection},
        providers::{
            LintConfig, LintFuture, LintResult, LintSession, LintSource, LintUpdate, linter,
        },
    },
};
use codemirror_state::{
    Assoc, Precedence,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, PhraseMap,
        StateConfig, TAB_SIZE, Text, TextInput, TransactionPlan,
    },
};
use codemirror_view::view::utf16::{EditorView, TransactionStep};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn clock() -> impl Fn(u64) -> Instant {
    let start = Instant::now();
    move |n| start + ms(n)
}

fn state(extension: Extension) -> EditorState {
    let text = Text::from_lines(&[&[0xd83d, 0xde00, 97], &[0xdc01]]).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

fn plan(state: &EditorState, changes: impl IntoIterator<Item = Change>) -> TransactionPlan {
    TransactionPlan::new(ChangeSet::of(state.text().len(), changes).unwrap())
}

fn ready(future: &mut LintFuture) -> LintResult {
    let Poll::Ready(value) = future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("expected a ready test provider");
    };
    value
}

#[test]
fn wake_and_deadline_follow_lint_6_9_8() {
    let at = clock();
    let provider = LintSource::new(|_| Vec::new());
    let settings = linter(
        None,
        LintConfig {
            delay: Some(ms(50)),
            ..LintConfig::default()
        },
    );
    let default = linter(Some(provider.clone()), LintConfig::default());
    let start = state(default.clone());
    let mut session = LintSession::new(&start, at(0)).unwrap();
    assert_eq!(session.wait_time(at(0)), Some(ms(750)));
    assert!(session.take_due(&start, at(749)).unwrap().is_none());
    assert!(session.take_due(&start, at(750)).unwrap().is_some());
    assert!(session.force(&start, at(751)).unwrap().is_none());

    let start = state(Extension::group([
        default,
        settings.clone(),
        linter(
            Some(provider),
            LintConfig {
                delay: Some(ms(40)),
                ..LintConfig::default()
            },
        ),
    ]));
    let replaced = |state| {
        plan(
            state,
            [Change::new(2..3, Text::from_lines(&[&[97]]).unwrap())],
        )
        .apply(state)
        .unwrap()
        .state
    };
    for (edit_at, early) in [(10, true), (11, false)] {
        let mut session = LintSession::new(&start, at(0)).unwrap();
        assert_eq!(session.wait_time(at(0)), Some(ms(50)));
        let edited = replaced(&start);
        assert_eq!(start.text(), edited.text());
        session.observe(&edited, at(edit_at)).unwrap();
        assert_eq!(session.wait_time(at(edit_at)), Some(ms(50 - edit_at)));
        assert!(session.take_due(&edited, at(49)).unwrap().is_none());
        let wake = session.take_due(&edited, at(50)).unwrap();
        assert_eq!(wake.is_some(), early);
        if !early {
            assert_eq!(session.wait_time(at(50)), Some(ms(11)));
            assert!(session.take_due(&edited, at(60)).unwrap().is_none());
            assert!(session.take_due(&edited, at(61)).unwrap().is_some());
        }
        assert_eq!(session.wait_time(at(61)), None);
    }

    let start = state(settings);
    let mut session = LintSession::new(&start, at(0)).unwrap();
    assert_eq!(session.wait_time(at(0)), Some(ms(50)));
    assert!(session.take_due(&start, at(50)).unwrap().is_none());
    assert_eq!(session.wait_time(at(50)), None);
}

#[test]
fn resolved_provider_registration_identity_drives_scheduling() {
    // Adapt the stages of the pinned lint_source_reconfigure browser trace.
    let at = clock();
    let starts = Arc::new(Mutex::new(Vec::new()));
    let checks = Arc::new(Mutex::new(Vec::new()));
    let source = |id| {
        let starts = starts.clone();
        let checks = checks.clone();
        linter(
            Some(LintSource::asynchronous(move |_| {
                starts.lock().unwrap().push(id);
                pending()
            })),
            LintConfig {
                needs_refresh: Some(Arc::new(move |_| {
                    checks.lock().unwrap().push(id);
                    false
                })),
                ..LintConfig::default()
            },
        )
    };
    let a = source('a');
    let b = source('b');
    let slot = Compartment::new();
    let unrelated = Compartment::new();
    let mut state = state(Extension::group([
        slot.of(a.clone()),
        unrelated.of(Extension::default()),
    ]));
    let mut session = LintSession::new(&state, at(0)).unwrap();
    let steps = [
        (vec![], Some('a'), None),
        (vec![], None, None),
        (vec![slot.reconfigure(a.clone())], None, Some('a')),
        (
            vec![unrelated.reconfigure(TAB_SIZE.of(2.try_into().unwrap()))],
            None,
            Some('a'),
        ),
        (
            vec![slot.reconfigure(b.clone()), slot.reconfigure(a.clone())],
            Some('a'),
            None,
        ),
        (vec![], None, None),
        (vec![slot.reconfigure(b.clone())], Some('b'), None),
        (
            vec![slot.reconfigure(a), slot.reconfigure(b)],
            Some('b'),
            None,
        ),
        (vec![slot.reconfigure(source('b'))], Some('b'), None),
        (vec![slot.reconfigure(Extension::default())], None, None),
    ];
    for (index, (effects, expected_start, expected_check)) in steps.into_iter().enumerate() {
        let now = at(index as u64);
        let changes = plan(&state, []).changes;
        let mut next = state.clone();
        for effect in effects {
            let mut reconfigure = plan(&next, []);
            reconfigure.effects.push(effect);
            next = reconfigure.apply(&next).unwrap().state;
        }
        if !state.same_snapshot(&next) {
            session
                .observe_update(
                    &LintUpdate {
                        view_update: None,
                        start_state: &state,
                        state: &next,
                        changes: changes.desc(),
                        selection_set: false,
                    },
                    now,
                )
                .unwrap();
        }
        assert_eq!(
            session.force(&next, now).unwrap().is_some(),
            expected_start.is_some()
        );
        assert_eq!(
            std::mem::take(&mut *starts.lock().unwrap()),
            expected_start.as_slice()
        );
        assert_eq!(
            std::mem::take(&mut *checks.lock().unwrap()),
            expected_check.as_slice()
        );
        assert_eq!(session.wait_time(now), None);
        state = next;
    }
}

#[test]
fn composed_updates_use_the_host_selection_request_not_a_selection_diff() {
    // Adapt lint_source_batch_changes, using an unchanged explicit selection.
    let at = clock();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let start = state(linter(
        Some(LintSource::new(|_| Vec::new())),
        LintConfig {
            needs_refresh: Some(Arc::new({
                let seen = seen.clone();
                move |update| {
                    seen.lock()
                        .unwrap()
                        .push((update.doc_changed(), update.selection_set));
                    assert_eq!(update.start_state.selection(), update.state.selection());
                    update.selection_set
                }
            })),
            ..LintConfig::default()
        },
    ));
    use codemirror_lint::lint::utf16::batch::providers::force_linting;
    let mut view = EditorView::new(start);
    let (mut before, _) = force_linting(&mut view).unwrap().unwrap();
    for (time, selection_set, doc_changed) in
        [(1, false, false), (2, true, false), (3, false, true)]
    {
        let units = |units: &[u16]| Text::from_lines(&[units]).unwrap();
        let insert = plan(view.state(), [Change::new(2..2, units(&[33]))]);
        let first = TransactionStep::apply(insert.prepare(view.state())).unwrap();
        let intermediate = &first.transaction().state;
        let replacement = if doc_changed {
            units(&[63])
        } else {
            Text::default()
        };
        let mut remove = plan(intermediate, [Change::new(2..3, replacement)]);
        if selection_set {
            remove.selection = Some(EditorSelection::single(0, 0));
        }
        let second = TransactionStep::apply(remove.prepare(intermediate)).unwrap();
        let update = view.update([first, second]).unwrap().unwrap();
        assert_eq!(update.doc_changed(), doc_changed);
        assert_eq!(
            force_linting(&mut view).unwrap().is_some(),
            selection_set || doc_changed
        );
        if time == 1 {
            // Suppressing this scan does not make old results valid.
            let stale = before
                .complete(
                    0,
                    Ok(vec![Arc::new(Diagnostic::new(
                        1..2,
                        Severity::Error,
                        vec![33],
                    ))]),
                    at(time),
                )
                .unwrap()
                .unwrap();
            assert_eq!(
                diagnostic_count(&stale.apply(view.state()).unwrap().state).unwrap(),
                0
            );
        }
    }
    assert_eq!(*seen.lock().unwrap(), [(false, false), (false, true)]);
}

#[test]
fn resolved_phrase_maps_replay_the_pinned_timer_trace() {
    let at = clock();
    let event_counts = Arc::new(Mutex::new((0, 0)));
    let phrases = Compartment::new();
    let unrelated = Compartment::new();
    let translation = Arc::new(PhraseMap::from([(vec![0xd800], vec![0xdc01])]));
    let map = |translation| StateConfig::default().with_phrases(translation);
    let mut state = state(Extension::group([
        phrases.of(Extension::default()),
        unrelated.of(Extension::default()),
        linter(
            Some(LintSource::asynchronous({
                let event_counts = event_counts.clone();
                move |_| {
                    event_counts.lock().unwrap().0 += 1;
                    pending()
                }
            })),
            LintConfig {
                delay: Some(ms(1000)),
                needs_refresh: Some(Arc::new({
                    let event_counts = event_counts.clone();
                    move |_| {
                        event_counts.lock().unwrap().1 += 1;
                        false
                    }
                })),
            },
        ),
    ]));
    let mut session = LintSession::new(&state, at(0)).unwrap();
    let steps = [
        (0, None),
        (
            100,
            Some(unrelated.reconfigure(TAB_SIZE.of(2.try_into().unwrap()))),
        ),
        (500, Some(phrases.reconfigure(map(translation.clone())))),
        (1000, None),
        (1500, None),
        (1600, Some(phrases.reconfigure(map(translation.clone())))),
        (
            1700,
            Some(phrases.reconfigure(map(Arc::new((*translation).clone())))),
        ),
        (2000, Some(phrases.reconfigure(Extension::default()))),
        (2700, None),
        (3000, None),
    ];
    let expected = include_str!("fixtures/lint_phrase_schedule.tsv");
    assert_eq!(steps.len(), expected.lines().count());
    for ((time, effect), row) in steps.into_iter().zip(expected.lines()) {
        let now = at(time);
        if let Some(effect) = effect {
            let mut plan = plan(&state, []);
            let changes = plan.changes.clone();
            plan.effects.push(effect);
            let next = plan.apply(&state).unwrap().state;
            session
                .observe_update(
                    &LintUpdate {
                        view_update: None,
                        start_state: &state,
                        state: &next,
                        changes: changes.desc(),
                        selection_set: false,
                    },
                    now,
                )
                .unwrap();
            state = next;
        }
        let _ = session.take_due(&state, now).unwrap();
        let wait = session
            .wait_time(now)
            .map_or_else(|| "-".into(), |wait| wait.as_millis().to_string());
        let (starts, checks) = *event_counts.lock().unwrap();
        let (label, expected) = row.split_once('\t').unwrap();
        assert_eq!(format!("{starts}\t{checks}\t{wait}"), expected, "{label}");
    }
}

#[test]
fn provider_order_and_worker_publications_preserve_exact_units_and_identity() {
    // The waiting/partial/complete stages follow lint_batch_identity, but
    // here the second registered provider completes first on a unit document.
    let at = clock();
    let a = Arc::new(Diagnostic::new(1..2, Severity::Error, vec![0xd800]));
    let b = Arc::new(Diagnostic::new(1..2, Severity::Warning, vec![0xdc00]));
    let starts = Arc::new(Mutex::new(Vec::new()));
    let source = |row: Arc<Diagnostic>| {
        let starts = starts.clone();
        LintSource::asynchronous(move |state| {
            assert_eq!(state.text().to_units(), [0xd83d, 0xde00, 97, 10, 0xdc01]);
            starts.lock().unwrap().push(row.message[0]);
            std::future::ready(Ok(vec![row.clone()]))
        })
    };
    let a_source = source(a.clone());
    let high =
        linter(Some(a_source.clone()), LintConfig::default()).with_precedence(Precedence::High);
    let start = state(Extension::group([
        linter(Some(source(b.clone())), LintConfig::default()),
        high.clone(),
        // Reusing a registration does not run it twice. A separate
        // registration of the same source is a different entry.
        high,
        linter(Some(a_source), LintConfig::default()),
        auto_panel(true),
        lint_gutter(None),
    ]));
    let mut session = LintSession::new(&start, at(0)).unwrap();
    let (mut batch, mut futures) = session.force(&start, at(1)).unwrap().unwrap();
    assert!(session.force(&start, at(2)).unwrap().is_none());
    assert_eq!(*starts.lock().unwrap(), [0xd800, 0xdc00, 0xd800]);
    assert_eq!(futures.len(), 3);
    assert!(
        batch
            .complete(1, ready(&mut futures[1]), at(3))
            .unwrap()
            .is_none()
    );
    assert!(batch.take_due(at(202)).is_none());
    assert!(!lint_panel_open(&start).unwrap());
    let partial = batch
        .take_due(at(203))
        .unwrap()
        .apply(&start)
        .unwrap()
        .state;
    assert!(lint_panel_open(&partial).unwrap());
    assert!(Arc::ptr_eq(
        &lint_panel_selection(&partial).unwrap().unwrap().diagnostic,
        &b
    ));

    assert!(
        batch
            .complete(0, ready(&mut futures[0]), at(204))
            .unwrap()
            .is_none()
    );
    assert_eq!(batch.wait_time(at(204)), Some(ms(200)));
    let final_plan = batch
        .complete(2, ready(&mut futures[2]), at(205))
        .unwrap()
        .unwrap();
    assert_eq!(batch.wait_time(at(205)), None);
    let selected = partial
        .update_specs(&[], Some(EditorSelection::single(1, 1)))
        .unwrap()
        .state;
    let full = final_plan.clone().apply(&selected).unwrap().state;
    let hover = lint_tooltip_at(&full, 1, Assoc::After).unwrap().unwrap();
    assert_eq!(hover.range, 1..2);
    let gutter = lint_gutter_markers(&full).unwrap().unwrap();
    let gutter = gutter.iter(0).next().unwrap();
    for list in [hover.diagnostics.as_slice(), gutter.value.diagnostics()] {
        assert_eq!(list.len(), 3);
        assert!(
            list.iter()
                .zip([&b, &a, &a])
                .all(|(row, expected)| Arc::ptr_eq(row, expected))
        );
    }

    let edited = plan(
        &partial,
        [Change::new(2..3, Text::from_lines(&[&[98]]).unwrap())],
    )
    .apply(&partial)
    .unwrap();
    let restored = TransactionPlan::new(edited.inverse)
        .apply(&edited.state)
        .unwrap()
        .state;
    assert_eq!(restored.text(), start.text());
    let after_stale = final_plan.apply(&restored).unwrap().state;
    let hover = lint_tooltip_at(&after_stale, 1, Assoc::After)
        .unwrap()
        .unwrap();
    let gutter = lint_gutter_markers(&after_stale).unwrap().unwrap();
    let gutter = gutter.iter(0).next().unwrap();
    for list in [hover.diagnostics.as_slice(), gutter.value.diagnostics()] {
        assert_eq!(list.len(), 1);
        assert!(Arc::ptr_eq(&list[0], &b));
    }
    assert!(Arc::ptr_eq(
        &lint_panel_selection(&after_stale)
            .unwrap()
            .unwrap()
            .diagnostic,
        &b
    ));
}
