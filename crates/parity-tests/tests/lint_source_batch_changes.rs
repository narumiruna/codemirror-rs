//! Replay against pinned @codemirror/lint 6.9.8, @codemirror/state 6.7.6, and
//! @codemirror/view 6.44.0. Run `capture_browser_fixture.mjs <archives> <chrome>
//! @codemirror/lint crates/parity-tests/tests/fixtures/lint_source_batch_changes.mjs`.

use std::{
    future::pending,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, Transaction,
    lint::{LintConfig, LintSession, LintSource, force_linting, linter},
    view::{EditorView, update_listener},
};
use serde_json::{Value, json};

#[test]
fn lint_sources_observe_the_composed_view_change() {
    let now = Instant::now();
    let session = Arc::new(Mutex::new(LintSession::default()));
    let starts = Arc::new(Mutex::new(Vec::new()));
    let checks = Arc::new(Mutex::new(Vec::new()));
    let linter = linter(
        Some(LintSource::asynchronous({
            let starts = starts.clone();
            move |state| {
                starts
                    .lock()
                    .unwrap()
                    .push(state.text().as_str().to_owned());
                pending()
            }
        })),
        LintConfig {
            delay: Some(Duration::from_secs(10)),
            needs_refresh: Some(Arc::new({
                let checks = checks.clone();
                move |update| {
                    checks.lock().unwrap().push(update.doc_changed());
                    update.selection_set
                }
            })),
            ..LintConfig::default()
        },
    );
    let listener = update_listener({
        let session = session.clone();
        move |update| {
            session.lock().unwrap().observe_update(update, now);
            Ok(())
        }
    });
    let state = EditorState::with_extensions("word", Extension::group([linter, listener])).unwrap();
    let mut view = EditorView::<()>::new(state);
    for line in include_str!("fixtures/lint_source_batch_changes.jsonl").lines() {
        let step: Value = serde_json::from_str(line).unwrap();
        let operation = step["operation"].as_str().unwrap();
        let edits: Option<Vec<(usize, usize, String)>> =
            serde_json::from_value(step["edits"].clone()).unwrap();
        if let Some(edits) = edits {
            let mut transactions: Vec<_> = edits
                .into_iter()
                .map(|(from, to, insert)| {
                    Transaction::new(ChangeSet::single(Change::new(from..to, insert)).unwrap())
                })
                .collect();
            if let Some(pos) =
                serde_json::from_value::<Option<usize>>(step["selection"].clone()).unwrap()
            {
                let last = transactions.pop().unwrap();
                transactions.push(last.with_selection(EditorSelection::single(pos, pos)));
            }
            view.update_batch(transactions, ()).unwrap();
        }
        let _ = force_linting(&mut session.lock().unwrap(), view.state(), now);
        assert_eq!(
            json!(std::mem::take(&mut *starts.lock().unwrap())),
            step["starts"],
            "{operation}: source starts"
        );
        assert_eq!(
            json!(std::mem::take(&mut *checks.lock().unwrap())),
            step["checks"],
            "{operation}: refresh checks"
        );
    }
}
