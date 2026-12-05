use std::sync::{Arc, Mutex};

use codemirror_rs::{
    lint::{
        Severity,
        utf16::batch::{
            Diagnostic, SET_DIAGNOSTICS_EFFECT, diagnostic_count,
            gutter::{GutterFilter, lint_gutter, lint_gutter_markers, lint_gutter_widget_marker},
            marker_filter, set_diagnostics,
            workers::LintRun,
        },
    },
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn severity(name: &str) -> Severity {
    match name {
        "hint" => Severity::Hint,
        "info" => Severity::Info,
        "warning" => Severity::Warning,
        "error" => Severity::Error,
        _ => panic!("unexpected severity {name}"),
    }
}

#[test]
fn unit_gutter_uses_stored_lines_and_filters_independently_of_body_lint() {
    let f: Value = serde_json::from_str(include_str!("fixtures/lint_unit_gutter.jsonl")).unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(f["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let diagnostics: Vec<(usize, usize, String, Vec<u16>)> =
        serde_json::from_value(f["diagnostics"].clone()).unwrap();
    let diagnostics: Arc<[_]> = diagnostics
        .into_iter()
        .map(|(start, end, name, message)| {
            Arc::new(Diagnostic::new(start..end, severity(&name), message))
        })
        .collect();
    fn id(source: &[Arc<Diagnostic>], diagnostic: &Arc<Diagnostic>) -> usize {
        source
            .iter()
            .position(|original| Arc::ptr_eq(original, diagnostic))
            .unwrap()
    }
    let gutter = Compartment::new();
    let body = Compartment::new();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::new(&[124, 124], false).into(),
            gutter.of(lint_gutter(None)),
            body.of(Extension::default()),
        ]),
    )
    .unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let filter: GutterFilter = {
        let calls = calls.clone();
        let diagnostics = diagnostics.clone();
        Arc::new(move |mut rows, state| {
            calls.lock().unwrap().push(json!([
                state.text().len(),
                state.selection().main().head(),
                rows.iter()
                    .map(|row| id(&diagnostics, row))
                    .collect::<Vec<_>>()
            ]));
            rows.retain(|d| d.severity != Severity::Error);
            rows.reverse();
            rows
        })
    };
    let mut previous = None;
    for row in f["rows"].as_array().unwrap() {
        let label = row["name"].as_str().unwrap();
        let op = &row["operation"];
        let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
        if let Some(change) = op["change"].as_array() {
            let at = |index: usize| change[index].as_u64().unwrap() as usize;
            let units: Vec<u16> = serde_json::from_value(change[2].clone()).unwrap();
            plan.changes = ChangeSet::of(
                state.text().len(),
                [Change::new(at(0)..at(1), state.to_text(&units).unwrap())],
            )
            .unwrap();
        }
        if let Some(head) = op["head"].as_u64() {
            plan.selection = Some(EditorSelection::single(head as usize, head as usize));
        }
        if let Some(set) = op["gutterSet"].as_array() {
            plan.effects.push(
                SET_DIAGNOSTICS_EFFECT.of(set
                    .iter()
                    .map(|i| diagnostics[i.as_u64().unwrap() as usize].clone())
                    .collect()),
            );
        }
        if op["filters"] == true {
            plan.effects.push(gutter.reconfigure(Extension::group([
                lint_gutter(Some(filter.clone())),
                lint_gutter(Some(filter.clone())),
            ])));
            plan.effects
                .push(body.reconfigure(marker_filter(|mut rows, _| {
                    rows.retain(|d| d.severity != Severity::Info);
                    Ok(rows)
                })));
        }
        if op["reject"] == true {
            plan.effects.push(gutter.reconfigure(Extension::group([
                lint_gutter(Some(filter.clone())),
                lint_gutter(Some(Arc::new(|rows, _| rows))),
            ])));
            assert!(plan.apply(&state).is_err(), "{label}");
        } else {
            state = plan.apply(&state).unwrap().state;
        }
        let markers = lint_gutter_markers(&state).unwrap().unwrap();
        assert_eq!(
            previous
                .as_ref()
                .is_some_and(|prev| Arc::ptr_eq(prev, &markers)),
            row["same"] == true,
            "{label}"
        );
        let expected = row["gutter"].as_array().unwrap();
        assert_eq!(markers.len(), expected.len(), "{label}");
        for (marker, entry) in markers.iter(0).zip(expected) {
            assert_eq!(
                json!([
                    marker.from,
                    marker.to,
                    marker
                        .value
                        .diagnostics()
                        .iter()
                        .map(|d| id(&diagnostics, d))
                        .collect::<Vec<_>>()
                ]),
                json!([entry[0], entry[1], entry[2]]),
                "{label}"
            );
            assert_eq!(
                marker.value.severity(),
                severity(entry[3].as_str().unwrap()),
                "{label}"
            );
        }
        let widget = lint_gutter_widget_marker(&state, 0..state.text().len()).unwrap();
        let ids: Vec<_> = widget
            .iter()
            .flat_map(|marker| marker.diagnostics())
            .map(|d| id(&diagnostics, d))
            .collect();
        let expected_inside: Vec<_> = expected
            .iter()
            .filter(|entry| {
                let from = entry[0].as_u64().unwrap() as usize;
                from > 0 && from < state.text().len()
            })
            .flat_map(|entry| {
                entry[2]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|id| id.as_u64().unwrap() as usize)
            })
            .collect();
        assert_eq!(ids, expected_inside, "{label}");
        assert_eq!(
            json!(diagnostic_count(&state).unwrap()),
            row["bodyCount"],
            "{label}"
        );
        assert_eq!(
            json!(std::mem::take(&mut *calls.lock().unwrap())),
            row["calls"],
            "{label}"
        );
        previous = Some(markers);
    }
}

#[test]
fn checked_publication_targets_both_fields_and_rejects_invalid_lines() {
    let text = Text::from_lines(&[&[0xd83d, 0xde00], &[98]]).unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        lint_gutter(None),
    )
    .unwrap();
    let first = Arc::new(Diagnostic::new(1..1, Severity::Info, vec![0xd800]));
    let state = set_diagnostics(&state, vec![first])
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    let run = LintRun::start(&state).unwrap().unwrap();
    let second = Arc::new(Diagnostic::new(3..8, Severity::Error, vec![0xdc00]));
    let current = run
        .finish(vec![second.clone()])
        .apply(&state)
        .unwrap()
        .state;
    assert_eq!(diagnostic_count(&current).unwrap(), 1);
    let markers = lint_gutter_markers(&current).unwrap().unwrap();
    let marker = markers.iter(0).next().unwrap();
    assert_eq!(marker.from, 3);
    assert!(Arc::ptr_eq(&marker.value.diagnostics()[0], &second));
    let invalid = Arc::new(Diagnostic::new(5..5, Severity::Warning, Vec::new()));
    assert!(
        set_diagnostics(&current, vec![invalid])
            .unwrap()
            .apply(&current)
            .is_err()
    );
    assert!(Arc::ptr_eq(
        &markers,
        &lint_gutter_markers(&current).unwrap().unwrap()
    ));
}
