use std::{
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

use codemirror_rs::{
    language::json::{json_parse_lint_source_utf16, json_parse_linter_utf16},
    language_data::json_language,
    lint::utf16::batch::{
        diagnostic_count, for_each_diagnostic,
        panel::{auto_panel, get_lint_panel},
        providers::{LintConfig, force_linting, lint_wait_time, linter},
    },
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionChanges, TransactionSpec, view::EditorView,
    },
};
use serde_json::{Value, json};

#[test]
fn raw_source_keeps_signed_positions_and_rejects_missing_lines() {
    for line in include_str!("fixtures/json_lint_signed.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let doc = Text::from_units(
            &row["doc"]
                .as_str()
                .unwrap()
                .encode_utf16()
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let raw = match json_parse_linter_utf16(&doc) {
            Ok(Some(point)) => json!([[point.position, point.position, "error", point.message]]),
            Err(codemirror_rs::EditError::InvalidRange) => json!("RangeError"),
            result => panic!("unexpected raw linter result: {result:?}"),
        };
        assert_eq!(raw, row["result"]);
        let byte = codemirror_rs::EditorState::new(row["doc"].as_str().unwrap());
        if raw[0][0] == -1 {
            assert_eq!(
                codemirror_rs::language::json::json_pinned_state_linter(&byte)
                    .unwrap()
                    .unwrap()
                    .position,
                -1
            );
            // The native byte validator reports its own proven byte location.
            assert_eq!(
                codemirror_rs::language::json::json_state_linter(&byte)[0].range,
                0..0
            );
        }
        use codemirror_rs::language::markdown::{
            MarkdownConfig, MarkdownJsonFence, markdown_syntax_utf16,
            markdown_utf16_with_json_fence,
        };
        let mount = if row["mounted"] == true {
            markdown_utf16_with_json_fence(
                MarkdownConfig::default(),
                MarkdownJsonFence::new("json", json_language().clone()),
            )
        } else {
            Extension::default()
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                mount,
                linter(Some(json_parse_lint_source_utf16()), LintConfig::default()),
            ]),
        )
        .unwrap();
        if row["mounted"] == true {
            assert_eq!(
                markdown_syntax_utf16(&state)
                    .unwrap()
                    .unwrap()
                    .json_overlays()
                    .len(),
                1
            );
        }
        let mut view = EditorView::new(state);
        let (mut batch, mut jobs) = force_linting(&mut view).unwrap().unwrap();
        let Poll::Ready(result) = jobs[0]
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        else {
            panic!("JSON source must be ready")
        };
        if let Ok(ds) = &result {
            let d = &ds[0];
            assert_eq!(json!(d.range.start), raw[0][0]);
            assert_eq!(json!(d.message), raw[0][3]);
            if d.range.start < 0 {
                assert_eq!(d.unit_range(), None);
            }
        }
        let plan = batch.complete_for(view.state(), 0, result, Instant::now());
        assert_eq!(plan.is_err(), row["failed"]);
        if let Ok(Some(p)) = plan {
            view.dispatch(&[p.as_spec()]).unwrap();
        }
        let mut visible = Vec::new();
        for_each_diagnostic(view.state(), |r, _| visible.push([r.start, r.end])).unwrap();
        assert_eq!(json!(visible), row["visible"]);
        assert_eq!(diagnostic_count(view.state()).unwrap(), row["count"]);
    }
}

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
        let mut scans = 0;
        assert!(lint_wait_time(&view, now).is_some());
        for (step, oracle) in row["steps"]
            .as_array()
            .unwrap()
            .iter()
            .zip(row["results"].as_array().unwrap())
        {
            let mut failed = false;
            match step.as_str() {
                Some("scan") => {
                    if let Some((mut batch, mut jobs)) = force_linting(&mut view).unwrap() {
                        assert_eq!(jobs.len(), 1);
                        let Poll::Ready(result) = jobs[0]
                            .as_mut()
                            .poll(&mut Context::from_waker(Waker::noop()))
                        else {
                            panic!("stock JSON source is not ready");
                        };
                        scans += 1;
                        match batch.complete_for(view.state(), 0, result, now) {
                            Ok(Some(plan)) => {
                                view.dispatch(&[plan.as_spec()]).unwrap();
                            }
                            Ok(None) => panic!("one successful source publishes immediately"),
                            Err(_) => failed = true,
                        }
                    }
                }
                Some("remove") => {
                    view.dispatch(&[TransactionSpec {
                        effects: &[slot.reconfigure(Extension::default())],
                        ..TransactionSpec::default()
                    }])
                    .unwrap();
                }
                Some("idle") => {}
                None => {
                    let from = step[0].as_u64().unwrap() as usize;
                    let to = step[1]
                        .as_u64()
                        .map_or(view.state().text().len(), |unit| unit as usize);
                    let units: Vec<u16> = serde_json::from_value(step[2].clone()).unwrap();
                    view.dispatch(&[TransactionSpec {
                        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                            range: from..to,
                            insert: TextInput::Units(&units),
                        }])),
                        ..TransactionSpec::default()
                    }])
                    .unwrap();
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
