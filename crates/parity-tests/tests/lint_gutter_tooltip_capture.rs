//! The host retains a tooltip's rows for the lifetime of the rendered marker.
//! Regenerate with `capture_browser_fixture.mjs <archives> <chrome> @codemirror/lint crates/parity-tests/tests/fixtures/lint_gutter_tooltip_capture.mjs`.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use codemirror_rs::{
    AnnotationType, Compartment, EditError, EditorState, Extension, Transaction,
    lint::{
        Action, Diagnostic, LintGutterConfig, Severity, active_lint_gutter_tooltip,
        capture_lint_gutter_tooltip_at, close_lint_gutter_tooltip, gutter_tooltip_list_filter,
        lint_gutter, open_lint_gutter_tooltip, set_diagnostics_for,
    },
};
use serde_json::{Value, json};

#[test]
fn line_marker_keeps_filtered_rows_but_uses_the_current_hover_time() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/lint_gutter_tooltip_capture.jsonl")).unwrap();
    let slot = Compartment::new();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let configure = |initial| {
        let calls = calls.clone();
        Extension::group([
            lint_gutter(LintGutterConfig {
                hover_time: Some(Duration::from_millis(if initial { 300 } else { 45 })),
                ..Default::default()
            }),
            gutter_tooltip_list_filter(move |mut rows, state| {
                let messages: Vec<_> = rows.iter().map(|d| &d.message).collect();
                calls.lock().unwrap().push(json!([
                    if initial { "initial" } else { "new" },
                    state.text().as_str(),
                    messages,
                ]));
                if initial {
                    rows.retain(|d| d.message == "span");
                } else {
                    rows.reverse();
                }
                rows
            }),
        ])
    };
    let mut state = EditorState::with_extensions(
        fixture["source"].as_str().unwrap(),
        slot.of(configure(true)),
    )
    .unwrap();
    assert_eq!(
        capture_lint_gutter_tooltip_at(&state, 1).unwrap_err(),
        EditError::InvalidRange
    );
    assert!(capture_lint_gutter_tooltip_at(&state, 0).unwrap().is_none());
    let action = AnnotationType::<Value>::new();
    let mut rendered = [None, None];
    for row in fixture["outputs"].as_array().unwrap() {
        let line = |i| state.text().line(i).unwrap().range.start;
        let step = row["step"].as_str().unwrap();
        let mut delay = None;
        let mut actions = Vec::new();
        match step {
            "publish" => {
                let (start, last) = (line(2), line(3));
                let diagnostics = [
                    (start..start + 3, Severity::Warning, "span"),
                    (start + 1..start + 2, Severity::Error, "inner"),
                    (last..last + 4, Severity::Info, "last"),
                ]
                .map(|(range, severity, name)| {
                    let mut diagnostic = Diagnostic::new(range, severity, name);
                    let action = action.clone();
                    diagnostic.actions.push(Action::new("Fix", move |_, live| {
                        Ok(Transaction::default()
                            .with_annotation(action.of(json!([name, live.start, live.end]))))
                    }));
                    diagnostic
                });
                state
                    .update(set_diagnostics_for(&state, diagnostics.to_vec()))
                    .unwrap();
                // Publication replaced both visible markers. Other steps keep
                // them (including a marker whose captured list is empty).
                rendered =
                    [start, last].map(|pos| capture_lint_gutter_tooltip_at(&state, pos).unwrap());
            }
            "configure" => {
                state
                    .update(
                        Transaction::default().with_effects([slot.reconfigure(configure(false))]),
                    )
                    .unwrap();
            }
            "prefix" => {
                state
                    .update(Transaction::new(state.changes([(0..0, "é")]).unwrap()))
                    .unwrap();
            }
            "hover first" | "hover last" => {
                let index = usize::from(step == "hover last");
                let anchor = line(index + 2);
                if let Some(content) = &rendered[index] {
                    let mut plan = content.plan(&state).unwrap().unwrap();
                    delay = Some(plan.tooltip().delay.as_millis());
                    let open = open_lint_gutter_tooltip(&state, anchor, plan.tooltip().clone())
                        .unwrap()
                        .unwrap();
                    state.update(open).unwrap();
                    let tr = plan
                        .plan_action(&state, 0, 0, Instant::now())
                        .unwrap()
                        .unwrap();
                    actions.push(tr.annotation(&action).unwrap().clone());
                }
            }
            "exit" => state
                .update(close_lint_gutter_tooltip(&state).unwrap())
                .unwrap(),
            _ => panic!("unknown step {step}"),
        }
        let tip = active_lint_gutter_tooltip(&state).map(|tip| {
            let messages: Vec<_> = tip.plan.diagnostics.iter().map(|d| &d.message).collect();
            json!({"pos": tip.position, "messages": messages})
        });
        assert_eq!(json!(state.text().as_str()), row["text"], "{step}");
        assert_eq!(json!(delay), row["delay"], "{step}");
        assert_eq!(json!(tip), row["tip"], "{step}");
        assert_eq!(json!(actions), row["actions"], "{step}");
        assert_eq!(
            json!(std::mem::take(&mut *calls.lock().unwrap())),
            row["calls"],
            "{step}"
        );
    }
}
