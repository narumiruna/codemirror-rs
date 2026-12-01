//! Replay effective lint configuration changes from the pinned browser plugin.

use std::{
    future::pending,
    num::NonZeroUsize,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use codemirror_rs::{
    ChangeSet, Compartment, EditorState, Extension, TAB_SIZE, Transaction,
    lint::{LintConfig, LintResult, LintSession, LintSource, force_linting, linter},
    view::{ViewUpdate, Viewport},
};
use serde_json::{Value, json};

#[test]
fn source_restarts_when_batched_reconfiguration_restores_the_same_registration() {
    let starts = Arc::new(Mutex::new(Vec::new()));
    let refresh_checks = Arc::new(Mutex::new(Vec::new()));
    let delay = Duration::from_secs(10);
    let source = |name| {
        let starts = starts.clone();
        let refresh_checks = refresh_checks.clone();
        linter(
            Some(LintSource::asynchronous(move |state| {
                starts
                    .lock()
                    .unwrap()
                    .push((name, state.text().as_str().to_owned()));
                pending::<LintResult>()
            })),
            LintConfig {
                delay: Some(delay),
                needs_refresh: Some(Arc::new(move |_| {
                    refresh_checks.lock().unwrap().push(name);
                    false
                })),
                ..Default::default()
            },
        )
    };
    let (a, b) = (source("a"), source("b"));
    let providers = Compartment::new();
    let unrelated = Compartment::new();
    let mut state = EditorState::with_extensions(
        "text",
        Extension::group([providers.of(a.clone()), unrelated.of(Extension::default())]),
    )
    .unwrap();
    let now = Instant::now();
    let mut session = LintSession::new(&state, now);
    let changes = ChangeSet::default().desc(state.text().len()).unwrap();
    let viewport = Viewport::complete(state.text());

    for row in include_str!("fixtures/lint_source_reconfigure.jsonl").lines() {
        let step: Value = serde_json::from_str(row).unwrap();
        let operation = step["operation"].as_str().unwrap();
        let configure = |extension: &Extension| providers.reconfigure(extension.clone());
        let effects = match operation {
            "initial" | "already started" => Vec::new(),
            "same registration" => vec![configure(&a)],
            "unrelated reconfigure" => {
                vec![unrelated.reconfigure(TAB_SIZE.of(NonZeroUsize::new(2).unwrap()))]
            }
            "cycle to a" => vec![configure(&b), configure(&a)],
            "switch to b" => vec![configure(&b)],
            "cycle to b" => vec![configure(&a), configure(&b)],
            _ => panic!("unknown operation: {operation}"),
        };
        if !effects.is_empty() {
            let start_state = state.clone();
            for effect in &effects {
                state
                    .update(Transaction::default().with_effects([effect.clone()]))
                    .unwrap();
            }
            session.observe_update(
                &ViewUpdate {
                    start_state: &start_state,
                    state: &state,
                    changes: &changes,
                    effects: &effects,
                    input_steps: &[],
                    transactions: &[],
                    start_viewport: &viewport,
                    viewport: &viewport,
                    selection_set: false,
                    viewport_changed: false,
                    height_changed: false,
                    layout_changed: false,
                    focus_changed: false,
                    focused: false,
                },
                now,
            );
        }
        let wait = session.wait_time(now);
        let run = force_linting(&mut session, &state, now);
        assert_eq!(
            json!(std::mem::take(&mut *starts.lock().unwrap())),
            step["starts"],
            "{operation}"
        );
        assert_eq!(
            json!(std::mem::take(&mut *refresh_checks.lock().unwrap())),
            step["refreshChecks"],
            "{operation}"
        );
        assert_eq!(wait, run.as_ref().map(|_| delay), "{operation}");
    }
}
