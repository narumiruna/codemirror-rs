use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use codemirror_rs::{
    Assoc,
    lint::{
        Severity,
        utf16::batch::{
            Action, Diagnostic,
            hover::{plan_lint_tooltip_at, tooltip_filter},
            set_diagnostics,
        },
    },
    utf16::{Change, ChangeSet, EditorSelection, EditorState, Text, TextInput, TransactionPlan},
};
use serde_json::{Value, json};

#[test]
fn actions_use_live_unit_markers_and_each_buttons_event_time() {
    let row: Value = serde_json::from_str(include_str!(
        "fixtures/lint_unit_tooltip_actions_browser.jsonl"
    ))
    .unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let diagnostics: Vec<_> = row["specs"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(id, row)| {
            let at = |index: usize| row[index].as_u64().unwrap() as usize;
            let message = serde_json::from_value(row[2].clone()).unwrap();
            let mut diagnostic = Diagnostic::new(at(0)..at(1), Severity::Warning, message);
            diagnostic.actions = row[3]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    let log = log.clone();
                    Action::new(
                        serde_json::from_value(name.clone()).unwrap(),
                        move |state, endpoints| {
                            log.lock()
                                .unwrap()
                                .push([id, index, endpoints.start, endpoints.end]);
                            let mut plan =
                                TransactionPlan::new(ChangeSet::of(state.text().len(), [])?);
                            plan.selection =
                                Some(EditorSelection::single(endpoints.start, endpoints.end));
                            Ok(plan)
                        },
                    )
                })
                .collect();
            Arc::new(diagnostic)
        })
        .collect();
    let list = |ids: &Value| -> Vec<Arc<Diagnostic>> {
        ids.as_array()
            .unwrap()
            .iter()
            .map(|id| diagnostics[id.as_u64().unwrap() as usize].clone())
            .collect()
    };
    let shown = list(&row["shown"]);
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        tooltip_filter(Arc::new(move |_, _| shown.clone())),
    )
    .unwrap();
    state = set_diagnostics(&state, list(&row["initial"]))
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    let mut tooltip = plan_lint_tooltip_at(&state, 2, Assoc::After)
        .unwrap()
        .unwrap();
    let buttons: Vec<_> = tooltip
        .tooltip()
        .diagnostics
        .iter()
        .map(|d| d.actions.iter().map(|a| &a.name).collect::<Vec<_>>())
        .collect();
    assert_eq!(json!(buttons), row["buttonNames"]);
    let start = Instant::now();
    for (index, step) in row["steps"].as_array().unwrap().iter().enumerate() {
        let op = &step["operation"];
        if let Some(edit) = op["edit"].as_array() {
            let at = |offset: usize| edit[offset].as_u64().unwrap() as usize;
            let insert: Vec<u16> = edit[2].as_str().unwrap().encode_utf16().collect();
            let changes = ChangeSet::of(
                state.text().len(),
                [Change::new(at(0)..at(1), state.to_text(&insert).unwrap())],
            )
            .unwrap();
            state = TransactionPlan::new(changes).apply(&state).unwrap().state;
        } else if op["set"].is_array() {
            state = set_diagnostics(&state, list(&op["set"]))
                .unwrap()
                .apply(&state)
                .unwrap()
                .state;
        } else {
            let time = start + Duration::from_millis(op["at"].as_u64().unwrap());
            let number = |key: &str| op[key].as_u64().unwrap() as usize;
            if let Some(plan) = tooltip
                .plan_action(&state, number("row"), number("button"), time)
                .unwrap()
            {
                state = plan.apply(&state).unwrap().state;
            }
        }
        let calls = std::mem::take(&mut *log.lock().unwrap());
        let range = state.selection().main();
        assert_eq!(json!(calls), step["calls"], "step {index}");
        assert_eq!(
            json!([range.anchor(), range.head()]),
            step["result"],
            "step {index}"
        );
    }
}
