use std::{
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

use codemirror_rs::{
    language::json::json_parse_lint_source_utf16,
    language_data::json_language,
    lint::utf16::batch::{
        diagnostic_count, for_each_diagnostic,
        panel::{auto_panel, get_lint_panel},
        providers::{LintConfig, LintSession, linter},
    },
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionChanges, TransactionSpec, view::EditorView,
    },
};
use serde_json::{Value, json};

#[test]
fn provider_and_diagnostics_panel_match_the_pinned_browser() {
    for line in include_str!("fixtures/json_utf16_lint_source.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let separator: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
        let slot = Compartment::new();
        let parser = if row["syntax"] == true {
            json_language().utf16_extension()
        } else {
            Extension::default()
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                parser,
                StateConfig::new(&separator, false).into(),
                slot.of(Extension::group([
                    linter(
                        Some(json_parse_lint_source_utf16()),
                        LintConfig {
                            delay: Some(Duration::from_secs(10)),
                            ..LintConfig::default()
                        },
                    ),
                    auto_panel(true),
                ])),
            ]),
        )
        .unwrap();
        let mut view = EditorView::new(state);
        let now = Instant::now();
        let mut session = LintSession::new(view.state(), now).unwrap();
        let mut scans = 0;
        assert_eq!(session.wait_time(now), Some(Duration::from_secs(10)));
        for (step, oracle) in row["steps"]
            .as_array()
            .unwrap()
            .iter()
            .zip(row["results"].as_array().unwrap())
        {
            let mut failed = false;
            match step.as_str() {
                Some("scan") => {
                    if let Some((mut batch, mut jobs)) = session.force(view.state(), now).unwrap() {
                        assert_eq!(jobs.len(), 1);
                        let Poll::Ready(result) = jobs[0]
                            .as_mut()
                            .poll(&mut Context::from_waker(Waker::noop()))
                        else {
                            panic!("stock JSON source is not ready");
                        };
                        scans += 1;
                        match batch.complete(0, result, now) {
                            Ok(Some(plan)) => {
                                let update = view.dispatch(&[plan.as_spec()]).unwrap();
                                session.observe_view(&update, now).unwrap();
                            }
                            Ok(None) => panic!("one successful source publishes immediately"),
                            Err(_) => failed = true,
                        }
                    }
                }
                Some("remove") => {
                    let update = view
                        .dispatch(&[TransactionSpec {
                            effects: &[slot.reconfigure(Extension::default())],
                            ..TransactionSpec::default()
                        }])
                        .unwrap();
                    session.observe_view(&update, now).unwrap();
                }
                Some("idle") => {}
                None => {
                    let from = step[0].as_u64().unwrap() as usize;
                    let to = step[1]
                        .as_u64()
                        .map_or(view.state().text().len(), |unit| unit as usize);
                    let units: Vec<u16> = serde_json::from_value(step[2].clone()).unwrap();
                    let update = view
                        .dispatch(&[TransactionSpec {
                            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                                range: from..to,
                                insert: TextInput::Units(&units),
                            }])),
                            ..TransactionSpec::default()
                        }])
                        .unwrap();
                    session.observe_view(&update, now).unwrap();
                }
                Some(step) => panic!("unsupported fixture step: {step}"),
            }
            let mut diagnostics = Vec::new();
            for_each_diagnostic(view.state(), |range, diag| {
                diagnostics.push(json!([
                    range.start,
                    range.end,
                    diag.range.start,
                    diag.range.end,
                    "error",
                    diag.message
                ]));
                assert_eq!(diag.severity, codemirror_rs::lint::Severity::Error);
            })
            .unwrap();
            let panel = get_lint_panel(&view);
            let labels: Vec<_> = panel
                .into_iter()
                .flat_map(|panel| panel.rows().iter().map(|row| &row.message))
                .collect();
            assert_eq!(
                json!({"scans": scans, "failed": failed, "count": diagnostic_count(view.state()).unwrap(),
                "diagnostics": diagnostics, "panel": panel.is_some(), "labels": labels}),
                *oracle,
                "{}: {step}",
                row["name"]
            );
        }
    }
}
