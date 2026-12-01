//! Replay the pinned Chromium trace from `fixtures/lint_snapshot_identity.mjs`.

use std::{sync::Arc, time::Instant};

use codemirror_lint::{
    Diagnostic, LintConfig, LintPanelKeyAction, LintRun, LintScheduler, LintState, Severity,
    close_lint_panel, diagnostic_count, lint_gutter, lint_gutter_markers, lint_panel_key_action,
    linter, open_lint_panel, set_diagnostics,
};
use codemirror_state::{Compartment, EditorSelection, EditorState, Extension, Transaction};
use codemirror_view::view::keymap::{KeyEvent, KeyModifiers};

fn edit(state: &EditorState, range: std::ops::Range<usize>, text: &str) -> Transaction {
    Transaction::new(state.changes([(range, text)]).unwrap())
}

#[test]
fn lint_snapshot_identity_matches_pinned_state() {
    let config = Compartment::new();
    let mut state =
        EditorState::with_extensions("é a b", config.of(linter(None, LintConfig::default())))
            .unwrap();
    let mut previous = None;
    let mut actual = Vec::new();
    for row in include_str!("fixtures/lint_snapshot_identity.tsv").lines() {
        let (label, _) = row.split_once('\t').unwrap();
        let transaction = match label {
            "initial" => None,
            "selection without markers" => {
                Some(Transaction::default().with_selection(EditorSelection::single(2, 2)))
            }
            "edit without markers" => Some(edit(&state, 0..0, "🦀")),
            "provider configuration" => {
                Some(
                    Transaction::default().with_effects([config.reconfigure(linter(
                        None,
                        LintConfig {
                            delay: Some(std::time::Duration::from_secs(1)),
                            ..LintConfig::default()
                        },
                    ))]),
                )
            }
            "empty publication" | "clear markers" => Some(set_diagnostics(Vec::new())),
            "publication" => Some(set_diagnostics(vec![
                Diagnostic::new(7..8, Severity::Warning, "a"),
                Diagnostic::new(9..10, Severity::Error, "b"),
            ])),
            "open panel" => Some(open_lint_panel(&state).unwrap()),
            "editor selection with panel open" => {
                Some(Transaction::default().with_selection(EditorSelection::single(0, 0)))
            }
            "select next panel row" => {
                let key = KeyEvent::new("ArrowDown", KeyModifiers::default());
                let Some(LintPanelKeyAction::Select(transaction)) =
                    lint_panel_key_action(&state, key)
                else {
                    panic!("expected panel selection");
                };
                Some(transaction)
            }
            "edit after markers" => {
                let end = state.text().len();
                Some(edit(&state, end..end, "!"))
            }
            "edit before markers" => Some(edit(&state, 0..0, "!")),
            "close panel" => Some(close_lint_panel(&state).unwrap()),
            "edit after clear" => Some(edit(&state, 0..1, "")),
            _ => panic!("unknown step: {label}"),
        };
        if let Some(transaction) = transaction {
            state.update(transaction).unwrap();
        }
        let snapshot = LintState::get(&state).unwrap();
        let same = previous.as_ref().map_or("-", |previous| {
            if Arc::ptr_eq(previous, &snapshot) {
                "1"
            } else {
                "0"
            }
        });
        actual.push(format!(
            "{label}\t{same}\t{}\t{}\t{}",
            diagnostic_count(&state),
            u8::from(snapshot.panel_open()),
            snapshot
                .selected()
                .map_or("-", |row| row.diagnostic.message.as_str())
        ));
        previous = Some(snapshot);
    }
    assert_eq!(
        actual.join("\n") + "\n",
        include_str!("fixtures/lint_snapshot_identity.tsv")
    );
}

#[test]
fn document_revision_advances_even_when_the_lint_snapshot_stays_the_same() {
    let mut state = EditorState::with_extensions(
        "abc",
        Extension::group([
            codemirror_lint::extension(),
            lint_gutter(Default::default()),
        ]),
    )
    .unwrap();
    let before = LintState::get(&state).unwrap();
    let diagnostic = Diagnostic::new(0..1, Severity::Error, "found");
    let now = Instant::now();
    let mut scheduler = LintScheduler::new(&state, now);
    let stale = scheduler
        .force(&state, now)
        .unwrap()
        .finish(vec![diagnostic.clone()]);
    state.update(edit(&state, 0..0, "!")).unwrap();
    state.update(edit(&state, 0..1, "")).unwrap();
    assert!(Arc::ptr_eq(&before, &LintState::get(&state).unwrap()));
    state.update(stale).unwrap();
    assert!(Arc::ptr_eq(&before, &LintState::get(&state).unwrap()));
    assert!(lint_gutter_markers(&state).unwrap().is_empty());
    let fresh = scheduler
        .force(&state, now)
        .unwrap()
        .finish(vec![diagnostic.clone()]);
    state.update(fresh).unwrap();
    assert_eq!(diagnostic_count(&state), 1);
    assert_eq!(lint_gutter_markers(&state).unwrap().len(), 1);

    // The lint version is independent of the snapshot, but not of installation.
    let before_detach = LintRun::start(&state).unwrap().finish(vec![diagnostic]);
    state
        .update(Transaction::default().with_effects([Extension::default().reconfigure()]))
        .unwrap();
    assert!(LintRun::start(&state).is_none());
    state
        .update(Transaction::default().with_effects([codemirror_lint::extension().append()]))
        .unwrap();
    state.update(before_detach).unwrap();
    assert_eq!(diagnostic_count(&state), 0);
}
