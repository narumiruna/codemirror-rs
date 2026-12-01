//! Replay the pinned Chromium trace from `fixtures/lint_phrase_schedule.mjs`.

use std::{
    future::pending,
    num::NonZeroUsize,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use codemirror_lint::{LintConfig, LintSession, LintSource, linter};
use codemirror_state::{
    Compartment, EditorState, Extension, PHRASES, PhraseMap, TAB_SIZE, Transaction,
};
use codemirror_view::view::{EditorView, update_listener};

fn replay(use_view_updates: bool) {
    let start = Instant::now();
    let now = Arc::new(AtomicU64::new(0));
    let starts = Arc::new(AtomicU64::new(0));
    let checks = Arc::new(AtomicU64::new(0));
    let session = Arc::new(Mutex::new(LintSession::default()));
    let phrases = Compartment::new();
    let unrelated = Compartment::new();
    let translation = Arc::new(PhraseMap::from([("Diagnostics".into(), "Problems".into())]));
    let listener = update_listener({
        let (session, now) = (session.clone(), now.clone());
        move |update| {
            if use_view_updates {
                session
                    .lock()
                    .unwrap()
                    .observe_update(update, start + Duration::from_millis(now.load(Relaxed)));
            }
            Ok(())
        }
    });
    let state = EditorState::with_extensions(
        "text",
        Extension::group([
            phrases.of(Extension::default()),
            unrelated.of(Extension::default()),
            listener,
            linter(
                Some(LintSource::asynchronous({
                    let starts = starts.clone();
                    move |_| {
                        starts.fetch_add(1, Relaxed);
                        pending()
                    }
                })),
                LintConfig {
                    delay: Some(Duration::from_millis(1000)),
                    needs_refresh: Some(Arc::new({
                        let checks = checks.clone();
                        move |_| {
                            checks.fetch_add(1, Relaxed);
                            false
                        }
                    })),
                    ..LintConfig::default()
                },
            ),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let steps = [
        (0, None),
        (
            100,
            Some(unrelated.reconfigure(TAB_SIZE.of(NonZeroUsize::new(2).unwrap()))),
        ),
        (
            500,
            Some(phrases.reconfigure(PHRASES.of(translation.clone()))),
        ),
        (1000, None),
        (1500, None),
        (
            1600,
            Some(phrases.reconfigure(PHRASES.of(translation.clone()))),
        ),
        (
            1700,
            Some(phrases.reconfigure(PHRASES.of(Arc::new((*translation).clone())))),
        ),
        (2000, Some(phrases.reconfigure(Extension::default()))),
        (2700, None),
        (3000, None),
    ];
    let expected = include_str!("fixtures/lint_phrase_schedule.tsv");
    assert_eq!(steps.len(), expected.lines().count());
    for ((elapsed, effect), row) in steps.into_iter().zip(expected.lines()) {
        now.store(elapsed, Relaxed);
        if let Some(effect) = effect {
            view.update_batch([Transaction::default().with_effects([effect])], ())
                .unwrap();
        }
        let time = start + Duration::from_millis(elapsed);
        let mut session = session.lock().unwrap();
        let _ = session.take_due(view.state(), time);
        let wait = session
            .wait_time(time)
            .map_or_else(|| "-".to_owned(), |wait| wait.as_millis().to_string());
        let [label, expected_starts, expected_checks, expected_wait] =
            row.split('\t').collect::<Vec<_>>().try_into().unwrap();
        assert_eq!(wait, expected_wait, "{label}: next wake");
        assert_eq!(
            starts.load(Relaxed).to_string(),
            expected_starts,
            "{label}: source starts"
        );
        if use_view_updates {
            assert_eq!(
                checks.load(Relaxed).to_string(),
                expected_checks,
                "{label}: refresh checks"
            );
        }
    }
}

#[test]
fn phrase_changes_restart_the_lint_timer_in_view_updates() {
    replay(true);
}

#[test]
fn phrase_changes_restart_the_lint_timer_in_state_snapshots() {
    replay(false);
}
