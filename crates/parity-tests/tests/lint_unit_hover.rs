use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Assoc, EditError,
    lint::{
        Severity,
        utf16::batch::{
            Diagnostic, diagnostic_count, diagnostic_markers,
            hover::{TooltipFilter, lint_tooltip_at, tooltip_filter},
            set_diagnostics,
        },
    },
    utf16::{
        ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

#[test]
fn unit_body_hover_matches_exact_pinned_hits_and_filter_order() {
    let mut rows = include_str!("fixtures/lint_unit_hover_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .peekable();
    let fixture = rows.peek().unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(fixture["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let diagnostics: Vec<(usize, usize, Vec<u16>)> =
        serde_json::from_value(fixture["diagnostics"].clone()).unwrap();
    let diagnostics: Vec<_> = diagnostics
        .into_iter()
        .map(|(from, to, message)| Arc::new(Diagnostic::new(from..to, Severity::Warning, message)))
        .collect();
    let slot = Compartment::new();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::new(&[124, 124], false).into(),
            slot.of(Extension::default()),
        ]),
    )
    .unwrap();
    let state = set_diagnostics(&state, diagnostics.clone())
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    let stored = diagnostic_markers(&state).unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    fn filter(
        name: &'static str,
        calls: &Arc<Mutex<Vec<Value>>>,
        run: impl Fn(Vec<Arc<Diagnostic>>) -> Vec<Arc<Diagnostic>> + Send + Sync + 'static,
    ) -> TooltipFilter {
        let calls = calls.clone();
        Arc::new(move |rows, state| {
            calls.lock().unwrap().push(json!([
                name,
                state.text().len(),
                rows.iter().map(|d| &d.message).collect::<Vec<_>>()
            ]));
            run(rows)
        })
    }
    let append = filter("append", &calls, |rows| {
        rows.into_iter()
            .map(|diagnostic| {
                let mut replacement = diagnostic.as_ref().clone();
                replacement.message.push(u16::from(b'!'));
                Arc::new(replacement)
            })
            .collect()
    });
    let reverse = filter("reverse", &calls, |mut rows| {
        rows.reverse();
        rows
    });
    let clear = filter("clear", &calls, |_| Vec::new());
    for row in rows {
        let names = row["configuration"].as_array().unwrap();
        let filter = |name: &Value| {
            tooltip_filter(match name.as_str().unwrap() {
                "append" => append.clone(),
                "reverse" => reverse.clone(),
                "clear" => clear.clone(),
                _ => panic!("unexpected filter"),
            })
        };
        let mut configure = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
        configure
            .effects
            .push(slot.reconfigure(Extension::group(names.iter().map(filter))));
        let view = configure.apply(&state).unwrap().state;
        assert!(Arc::ptr_eq(&stored, &diagnostic_markers(&view).unwrap()));
        assert_eq!(json!(diagnostic_count(&view).unwrap()), row["count"]);
        for expected in row["hits"].as_array().unwrap() {
            let pos = expected["pos"].as_u64().unwrap() as usize;
            let side = if expected["side"] == -1 {
                Assoc::Before
            } else {
                Assoc::After
            };
            let result = lint_tooltip_at(&view, pos, side).unwrap();
            let calls = std::mem::take(&mut *calls.lock().unwrap());
            let bounds = result.as_ref().map(|tip| [tip.range.start, tip.range.end]);
            let mut messages = Vec::new();
            if let Some(result) = result {
                for row in result.diagnostics {
                    if names.is_empty() {
                        assert!(
                            diagnostics
                                .iter()
                                .any(|original| Arc::ptr_eq(original, &row))
                        );
                    }
                    messages.push(row.message.clone());
                }
            }
            let label = format!("{names:?} at {pos} on {side:?}");
            assert_eq!(json!(bounds), expected["range"], "{label}");
            assert_eq!(json!(messages), expected["messages"], "{label}");
            assert_eq!(json!(calls), expected["calls"], "{label}");
        }
    }
    assert!(matches!(
        lint_tooltip_at(&state, state.text().len() + 1, Assoc::After),
        Err(EditError::InvalidRange)
    ));
}
