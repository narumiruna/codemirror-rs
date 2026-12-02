//! Replay synthetic events on the pinned Diagnostics panel in Chromium. From the root:
//! `node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archives> <chrome> @codemirror/lint crates/lint/tests/fixtures/lint_panel_actions.mjs`

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use codemirror_lint::{
    Action, Diagnostic, LintPanelRowContent, LintPanelRowId, LintState, Severity, close_lint_panel,
    lint_panel_legacy_key_action, lint_panel_presentation, marker_list_filter, open_lint_panel,
    plan_lint_panel_button, plan_lint_panel_row_selection, run_action, set_diagnostics_for,
};
use codemirror_state::{AnnotationType, EditorState, Transaction};
use codemirror_view::view::{EditorView, keymap::KeyModifiers};

fn dispatch(view: &mut EditorView<()>, tr: Transaction) {
    view.update(tr, (), |_| (None, ())).unwrap();
}

fn target_row(view: &EditorView<()>) -> Option<LintPanelRowId> {
    Some(lint_panel_presentation(view)?.rows.iter().find(|row| {
        matches!(&row.content, LintPanelRowContent::Diagnostic(d) if d.message == "target")
    })?.id)
}

fn lead() -> Diagnostic {
    Diagnostic::new(4..6, Severity::Warning, "lead")
}

fn replay(scenario: &str) {
    let split = scenario == "split";
    let activation = AnnotationType::new();
    let mut target = Diagnostic::new(if split { 4..8 } else { 7..9 }, Severity::Warning, "target");
    let actions: &[_] = if split {
        &["Fix"]
    } else {
        &["Fix", "Format", "Discard"]
    };
    for &name in actions {
        let activation = activation.clone();
        target.actions.push(Action::new(name, move |state, range| {
            let tr = match name {
                "Fix" if !split => {
                    Transaction::new(state.changes([(range.start..range.start, "x")])?)
                }
                "Discard" => set_diagnostics_for(state, vec![lead()]),
                _ => Transaction::default(),
            };
            Ok(tr.with_annotation(activation.of(format!("{name}:{}..{}", range.start, range.end))))
        }));
    }
    let target = Arc::new(target);
    let diagnostics = if split {
        vec![
            target.as_ref().clone(),
            Diagnostic::new(6..6, Severity::Warning, "point"),
            Diagnostic::new(9..13, Severity::Warning, "tail"),
        ]
    } else {
        vec![lead(), target.as_ref().clone()]
    };
    let filter = marker_list_filter(move |mut diagnostics, _| {
        for entry in &mut diagnostics {
            if entry.message == "target" {
                *entry = target.clone();
            }
        }
        diagnostics
    });
    let text = if split {
        "😀abcd tail"
    } else {
        "😀aa\nbb cc"
    };
    let mut view = EditorView::new(EditorState::with_extensions(text, filter).unwrap());
    let publish = |view: &mut EditorView<()>| {
        dispatch(view, set_diagnostics_for(view.state(), diagnostics.clone()));
    };
    publish(&mut view);
    let open = open_lint_panel(view.state()).unwrap();
    dispatch(&mut view, open);
    if split {
        let changes = view.state().changes([(6..6, "🦀")]).unwrap();
        dispatch(&mut view, Transaction::new(changes));
        let live = LintState::get(view.state()).unwrap();
        let legacy = run_action(view.state(), &live.panel_diagnostics()[0], 0)
            .unwrap()
            .unwrap();
        assert_eq!(legacy.annotation(&activation).unwrap(), "Fix:4..12");
    }

    let mut row_id = target_row(&view).unwrap();
    let now = Instant::now();
    for line in include_str!("fixtures/lint_panel_actions.tsv").lines() {
        let [case, step, kind, ms, index, expected, expected_selected] =
            line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        if case != scenario {
            continue;
        }
        let now = now + Duration::from_millis(ms.parse().unwrap());
        match step {
            "retained publication before cutoff" => {
                publish(&mut view);
                assert_eq!(target_row(&view), Some(row_id));
            }
            "reopened panel resets timer" => {
                let close = close_lint_panel(view.state()).unwrap();
                dispatch(&mut view, close);
                assert!(
                    plan_lint_panel_button(&view, row_id, 0, now)
                        .unwrap()
                        .is_none()
                );
                let reopen = open_lint_panel(view.state()).unwrap();
                dispatch(&mut view, reopen);
                let new_id = target_row(&view).unwrap();
                assert_ne!(new_id, row_id);
                assert!(
                    plan_lint_panel_button(&view, row_id, 0, now)
                        .unwrap()
                        .is_none()
                );
                row_id = new_id;
            }
            "new row after removal" => {
                publish(&mut view);
                let new_id = target_row(&view).unwrap();
                assert_ne!(new_id, row_id);
                assert!(plan_lint_panel_row_selection(&view, row_id).is_none());
                row_id = new_id;
            }
            _ => (),
        }
        let action = if kind == "keydown" {
            lint_panel_legacy_key_action(view.state(), 70, KeyModifiers::default())
                .unwrap()
                .plan_action(view.state())
                .unwrap()
        } else {
            plan_lint_panel_button(&view, row_id, index.parse().unwrap(), now).unwrap()
        };
        let mut events = Vec::new();
        if let Some(action) = action {
            events.push(action.annotation(&activation).unwrap().clone());
            dispatch(&mut view, action);
        }
        // The click bubbles even when its action was suppressed. Hit-test the
        // saved row ID again after any action transaction has been accepted.
        if kind == "click"
            && let Some(select) = plan_lint_panel_row_selection(&view, row_id)
        {
            let range = select.selection().unwrap().main();
            events.push(format!(
                "select:{}..{}:{}",
                range.anchor(),
                range.head(),
                u8::from(select.scroll_into_view())
            ));
            dispatch(&mut view, select);
        }
        assert_eq!(
            if events.is_empty() {
                "-".into()
            } else {
                events.join(",")
            },
            expected,
            "{step}"
        );
        let lint = LintState::get(view.state()).unwrap();
        assert_eq!(
            lint.selected().unwrap().diagnostic.message,
            expected_selected,
            "{step}"
        );
    }
}

#[test]
fn retained_panel_buttons_debounce_without_blocking_click_selection_or_shortcuts() {
    replay("retained");
}

#[test]
fn panel_buttons_and_shortcuts_use_the_end_in_marker_layer_order() {
    replay("split");
}
