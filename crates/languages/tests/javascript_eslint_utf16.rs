use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Waker},
    time::Instant,
};

use codemirror_languages::language::{
    html::html_language,
    javascript::{
        EslintUnitFinding, EslintUnitFix, JavascriptOptions, es_lint_utf16, javascript_language,
    },
};
use codemirror_lint::lint::{
    Severity,
    utf16::batch::{
        hover::plan_lint_tooltip_at,
        providers::{LintSession, linter},
        set_diagnostics,
    },
};
use codemirror_state::{
    Assoc,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
    },
};
use serde_json::{Value, json};

fn n(value: &Value) -> usize {
    value.as_u64().unwrap() as usize
}
fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}
fn finding(value: &Value) -> EslintUnitFinding {
    EslintUnitFinding {
        line: n(&value["line"]),
        column: n(&value["column"]),
        end_line: value.get("endLine").map(n),
        end_column: value.get("endColumn").map(n),
        severity: n(&value["severity"]) as u8,
        message: units(&value["message"]),
        rule_id: value.get("ruleId").map(units),
        fix: value.get("fix").map(|fix| EslintUnitFix {
            range: n(&fix["range"][0])..n(&fix["range"][1]),
            text: units(&fix["text"]),
        }),
    }
}

#[test]
fn host_regions_report_exact_units_and_current_marker_actions() {
    for line in include_str!("fixtures/javascript_eslint_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let inputs = row["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                row.as_array()
                    .unwrap()
                    .iter()
                    .map(finding)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let verify = calls.clone();
        let makes = Arc::new(AtomicUsize::new(0));
        let count = makes.clone();
        let source = es_lint_utf16(
            move |input, config| {
                let mut verify = verify.lock().unwrap();
                let next = verify.len();
                verify.push(json!([input, config]));
                inputs[next].clone()
            },
            row.get("config").cloned(),
            move || {
                count.fetch_add(1, Ordering::Relaxed);
                vec!["yes".into()]
            },
        );
        let parser = match row["mode"].as_str().unwrap() {
            "js" => javascript_language(Default::default()).utf16_extension(),
            "tsx" => javascript_language(JavascriptOptions {
                jsx: true,
                typescript: true,
            })
            .utf16_extension(),
            "html" => html_language().with_stock_mounts().utf16_extension(),
            _ => unreachable!(),
        };
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let separator = row.get("separator").map(units).unwrap_or_default();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                StateConfig::default()
                    .with_line_separator(&separator)
                    .into(),
                parser,
                linter(Some(source), Default::default()),
            ]),
        )
        .unwrap();
        let now = Instant::now();
        let mut lint = LintSession::new(&state, now).unwrap();
        let (_, mut futures) = lint.force(&state, now).unwrap().unwrap();
        assert_eq!(futures.len(), 1);
        let Poll::Ready(result) = futures[0]
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        else {
            panic!("expected ready findings")
        };
        let diagnostics = result.unwrap();
        assert_eq!(
            json!(*calls.lock().unwrap()),
            row["calls"],
            "{}",
            row["name"]
        );
        assert_eq!(makes.load(Ordering::Relaxed), n(&row["ruleCalls"]));
        let marked = set_diagnostics(&state, diagnostics.clone())
            .unwrap()
            .apply(&state)
            .unwrap()
            .state;
        let mut encoded = Vec::new();
        for diagnostic in &diagnostics {
            let mut picks = Vec::new();
            for (index, action) in diagnostic.actions.iter().enumerate() {
                let mut tooltip = plan_lint_tooltip_at(
                    &marked,
                    diagnostic.unit_range().unwrap().start,
                    Assoc::After,
                )
                .unwrap()
                .unwrap();
                let row = tooltip
                    .tooltip()
                    .diagnostics
                    .iter()
                    .position(|item| Arc::ptr_eq(item, diagnostic))
                    .unwrap();
                let change = ChangeSet::of(
                    marked.text().len(),
                    [Change::new(
                        0..0,
                        Text::from_units(&[0xd83d, 0xdc3e]).unwrap(),
                    )],
                )
                .unwrap();
                let moved = marked.update(&change, None).unwrap().state;
                let plan = tooltip
                    .plan_action(&moved, row, index, now)
                    .unwrap()
                    .unwrap();
                let changes: Vec<_> = plan
                    .changes
                    .iter_changes(true)
                    .map(|(range, _, insert)| json!([range.start, range.end, insert.to_units()]))
                    .collect();
                assert_eq!(changes.len(), 1);
                let applied = plan.apply(&moved).unwrap();
                picks.push(json!([
                    action.name,
                    changes[0],
                    applied.state.text().to_lines(),
                    applied.scroll_into_view
                ]));
            }
            let severity = match diagnostic.severity {
                Severity::Warning => "warning",
                Severity::Error => "error",
                _ => unreachable!(),
            };
            encoded.push(json!([
                diagnostic.range.start,
                diagnostic.range.end,
                diagnostic.message,
                diagnostic.source,
                severity,
                picks
            ]));
        }
        assert_eq!(json!(encoded), row["diagnostics"], "{}", row["name"]);
    }
}
