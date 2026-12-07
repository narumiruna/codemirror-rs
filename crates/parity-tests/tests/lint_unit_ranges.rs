use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Precedence, RangeValue,
    lint::{
        Severity,
        utf16::batch::{
            Diagnostic, SET_DIAGNOSTICS_EFFECT, diagnostic_count, diagnostic_markers,
            for_each_diagnostic, marker_class, marker_filter, next_diagnostic,
            panel::{
                auto_panel, close_lint_panel, lint_panel_open, lint_panel_selection,
                open_lint_panel, select_panel_diagnostic,
            },
            previous_diagnostic, set_diagnostics,
        },
    },
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, READ_ONLY,
        StateConfig, StateContext, Text, TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn document(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn name(severity: Severity) -> &'static str {
    match severity {
        Severity::Hint => "hint",
        Severity::Info => "info",
        Severity::Warning => "warning",
        Severity::Error => "error",
    }
}

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/lint_unit_ranges.jsonl")).unwrap()
}

fn source_diagnostics(fixture: &Value) -> Vec<(usize, Arc<Diagnostic>)> {
    fixture["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let number = |index: usize| row[index].as_u64().unwrap() as usize;
            let severity = match row[3].as_str().unwrap() {
                "hint" => Severity::Hint,
                "info" => Severity::Info,
                "warning" => Severity::Warning,
                "error" => Severity::Error,
                _ => panic!("unknown severity"),
            };
            (
                number(2),
                Arc::new(Diagnostic {
                    range: number(0) as i128..number(1) as i128,
                    severity,
                    message: serde_json::from_value(row[4].clone()).unwrap(),
                    render_message: None,
                    source: serde_json::from_value(row[5].clone()).unwrap(),
                    mark_class: serde_json::from_value(row[6].clone()).unwrap(),
                    actions: Vec::new(),
                }),
            )
        })
        .collect()
}

fn diagnostic_id(source: &[(usize, Arc<Diagnostic>)], diagnostic: &Arc<Diagnostic>) -> usize {
    source
        .iter()
        .find(|(_, original)| Arc::ptr_eq(original, diagnostic))
        .unwrap()
        .0
}

fn markers_json(state: &EditorState, diagnostics: &[(usize, Arc<Diagnostic>)]) -> Value {
    let markers: Vec<_> = diagnostic_markers(state)
        .unwrap()
        .iter(0)
        .map(|mark| {
            let value = &mark.value;
            let level = value
                .diagnostics()
                .iter()
                .map(|d| d.severity)
                .max()
                .unwrap();
            json!([
                mark.from,
                mark.to,
                value.is_point(),
                value.end_side() > 0,
                value
                    .diagnostics()
                    .iter()
                    .map(|d| diagnostic_id(diagnostics, d))
                    .collect::<Vec<_>>(),
                name(level),
                marker_class(value),
            ])
        })
        .collect();
    json!(markers)
}

#[test]
fn unit_lint_preserves_overlaps_source_identity_and_stored_line_geometry() {
    let fixture = fixture();
    let text = document(&fixture["lines"]);
    let diagnostics = source_diagnostics(&fixture);
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        StateConfig::new(&[124, 124], false).into(),
    )
    .unwrap();
    let before = state.clone();
    let mut retained = None;
    for row in fixture["snapshots"].as_array().unwrap() {
        let op = &row["operation"];
        let label = row["name"].as_str().unwrap();
        let old = &state;
        if op["set"].is_array() || op["changes"].is_array() {
            let changes: Vec<(usize, usize, Vec<u16>)> =
                op.get("changes").map_or_else(Vec::new, |value| {
                    serde_json::from_value(value.clone()).unwrap()
                });
            let changes = ChangeSet::of(
                old.text().len(),
                changes
                    .into_iter()
                    .map(|(from, to, units)| Change::new(from..to, old.to_text(&units).unwrap())),
            )
            .unwrap();
            let mut plan = if let Some(ids) = op["set"].as_array() {
                set_diagnostics(
                    old,
                    ids.iter()
                        .map(|i| diagnostics[i.as_u64().unwrap() as usize].1.clone())
                        .collect(),
                )
                .unwrap()
            } else {
                TransactionPlan::new(ChangeSet::of(old.text().len(), []).unwrap())
            };
            plan.changes = changes;
            state = plan.apply(old).unwrap().state;
            if retained.is_none() {
                retained = Some(state.clone());
            }
        }
        let view = if op["retained"] == true {
            retained.as_ref().unwrap()
        } else if op["uninstalled"] == true {
            &before
        } else {
            &state
        };
        assert_eq!(
            json!(diagnostic_count(view).unwrap()),
            row["count"],
            "{label}"
        );
        let mut located = Vec::new();
        for_each_diagnostic(view, |range, diagnostic| {
            located.push(json!([
                diagnostic_id(&diagnostics, &diagnostic),
                range.start,
                range.end,
                diagnostic.range.start,
                diagnostic.range.end,
                diagnostic.message,
                diagnostic.source
            ]))
        })
        .unwrap();
        assert_eq!(json!(located), row["located"], "{label}");
        assert_eq!(markers_json(view, &diagnostics), row["markers"], "{label}");
        for (index, query) in row["navigation"].as_array().unwrap().iter().enumerate() {
            let at = |i: usize| query[i].as_u64().unwrap() as usize;
            let state = view
                .update_specs(&[], Some(EditorSelection::single(at(0), at(1))))
                .unwrap()
                .state;
            let encode = |plan: Option<TransactionPlan>| {
                plan.map_or(Value::Null, |plan| {
                    assert!(plan.changes.is_empty());
                    let next = plan.selection.as_ref().unwrap().main();
                    json!([next.anchor(), next.head(), plan.scroll_into_view])
                })
            };
            assert_eq!(
                encode(next_diagnostic(&state).unwrap()),
                query[2][0],
                "{label} next {index}"
            );
            assert_eq!(
                encode(previous_diagnostic(&state).unwrap()),
                query[2][1],
                "{label} previous {index}"
            );
        }
    }
}

#[test]
fn unit_marker_filters_read_the_result_and_run_for_every_publication() {
    let fixture = fixture();
    let text = document(&fixture["lines"]);
    let expected = &fixture["filtered"];
    let diagnostics = Arc::new(source_diagnostics(&fixture));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let log = |name| {
        let calls = calls.clone();
        let diagnostics = diagnostics.clone();
        move |list: &[Arc<Diagnostic>], state: &StateContext<'_>| {
            calls.lock().unwrap().push(json!([
                name,
                state.text().len(),
                state.selection().main().head(),
                *state.facet(&READ_ONLY)?,
                list.iter()
                    .map(|d| diagnostic_id(&diagnostics, d))
                    .collect::<Vec<_>>()
            ]));
            Ok(())
        }
    };
    let first = {
        let log = log("first");
        marker_filter(move |mut list, state| {
            log(&list, state)?;
            list.retain(|d| d.severity != Severity::Error);
            list.reverse();
            Ok(list)
        })
        .with_precedence(Precedence::High)
    };
    let second = {
        let log = log("second");
        let extra = diagnostics[3].1.clone();
        marker_filter(move |mut list, state| {
            log(&list, state)?;
            list.insert(0, extra.clone());
            Ok(list)
        })
    };
    let comp = Compartment::new();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::new(&[124, 124], false).into(),
            comp.of(Extension::default()),
        ]),
    )
    .unwrap();
    let effect = |ids: &[usize]| {
        SET_DIAGNOSTICS_EFFECT.of(ids
            .iter()
            .map(|&index| diagnostics[index].1.clone())
            .collect())
    };
    let changes = ChangeSet::of(
        state.text().len(),
        [Change::new(1..1, state.to_text(&[122]).unwrap())],
    )
    .unwrap();
    let mut plan = TransactionPlan::new(changes);
    plan.selection = Some(EditorSelection::single(2, 2));
    plan.effects = vec![
        comp.reconfigure(Extension::group([second, first, READ_ONLY.of(true)])),
        effect(&[1, 0]),
        effect(&[2, 1, 6, 0]),
    ];
    let filtered = plan.apply(&state).unwrap().state;
    assert_eq!(
        markers_json(&filtered, &diagnostics),
        expected["withFilters"]
    );
    let mut plan = TransactionPlan::new(ChangeSet::of(filtered.text().len(), []).unwrap());
    plan.effects
        .push(comp.reconfigure(codemirror_rs::lint::utf16::batch::extension()));
    let unfiltered = plan.apply(&filtered).unwrap().state;
    assert!(Arc::ptr_eq(
        &diagnostic_markers(&filtered).unwrap(),
        &diagnostic_markers(&unfiltered).unwrap()
    ));
    assert_eq!(
        markers_json(&unfiltered, &diagnostics),
        expected["noFilterReconfigure"]
    );
    let mut plan = TransactionPlan::new(ChangeSet::of(unfiltered.text().len(), []).unwrap());
    plan.effects.push(effect(&[1]));
    let republished = plan.apply(&unfiltered).unwrap().state;
    assert_eq!(
        markers_json(&republished, &diagnostics),
        expected["noFilterRepublish"]
    );
    assert_eq!(json!(*calls.lock().unwrap()), expected["calls"]);
}

#[test]
fn unit_panel_maps_its_own_row_and_checks_raw_publication_count() {
    let fixture = fixture();
    let text = document(&fixture["lines"]);
    let diagnostics = source_diagnostics(&fixture);
    let comp = Compartment::new();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::new(&[124, 124], false).into(),
            comp.of(Extension::default()),
        ]),
    )
    .unwrap();
    for row in fixture["panels"].as_array().unwrap() {
        let op = &row["operation"];
        let label = row["name"].as_str().unwrap();
        let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
        let maybe_plan = if op["open"] == true {
            open_lint_panel(&state).unwrap()
        } else if op["close"] == true {
            close_lint_panel(&state).unwrap()
        } else if let Some(config) = op["config"].as_str() {
            let mut inputs = vec![auto_panel(false), auto_panel(true)];
            if config == "filter-all" {
                inputs.push(marker_filter(|_, _| Ok(Vec::new())));
            }
            plan.effects
                .push(comp.reconfigure(Extension::group(inputs)));
            Some(plan)
        } else if let Some(ids) = op["set"].as_array() {
            Some(
                set_diagnostics(
                    &state,
                    ids.iter()
                        .map(|i| diagnostics[i.as_u64().unwrap() as usize].1.clone())
                        .collect(),
                )
                .unwrap(),
            )
        } else if let Some(query) = op["selection"].as_array() {
            let at = |i: usize| query[i].as_u64().unwrap() as usize;
            plan.selection = Some(EditorSelection::single(at(0), at(1)));
            Some(plan)
        } else if let Some(edit) = op["edit"].as_array() {
            let at = |i: usize| edit[i].as_u64().unwrap() as usize;
            let insert: Vec<u16> = edit[2].as_str().unwrap().encode_utf16().collect();
            plan.changes = ChangeSet::of(
                state.text().len(),
                [Change::new(at(0)..at(1), state.to_text(&insert).unwrap())],
            )
            .unwrap();
            Some(plan)
        } else {
            None
        };
        assert_eq!(
            usize::from(maybe_plan.is_some()),
            row["dispatches"].as_u64().unwrap() as usize,
            "{label}"
        );
        if let Some(plan) = maybe_plan {
            let next = plan.apply(&state).unwrap().state;
            if row["same"] == true {
                assert!(
                    Arc::ptr_eq(
                        &diagnostic_markers(&state).unwrap(),
                        &diagnostic_markers(&next).unwrap()
                    ),
                    "{label}"
                );
            }
            state = next;
        }
        assert_eq!(
            json!(lint_panel_open(&state).unwrap()),
            row["panel"],
            "{label}"
        );
        assert_eq!(
            json!(diagnostic_count(&state).unwrap()),
            row["count"],
            "{label}"
        );
        let selected = lint_panel_selection(&state).unwrap().map(|selection| {
            json!([
                diagnostic_id(&diagnostics, &selection.diagnostic),
                selection.anchor,
                selection.head,
            ])
        });
        assert_eq!(json!(selected), row["selected"], "{label}");
        if label == "manual panel publication" {
            let diagnostic = &diagnostics[4].1;
            let select = select_panel_diagnostic(&state, diagnostic)
                .unwrap()
                .unwrap();
            assert!(select.scroll_into_view);
            let moved = select.apply(&state).unwrap().state;
            let row = lint_panel_selection(&moved).unwrap().unwrap();
            assert!(Arc::ptr_eq(&row.diagnostic, diagnostic));
            assert_eq!((row.anchor, row.head), (6, 6));
            assert_eq!(moved.selection().main().head(), 6);
            assert!(
                select_panel_diagnostic(&state, &Arc::new(diagnostic.as_ref().clone()))
                    .unwrap()
                    .is_none()
            );
        }
    }
}

#[test]
fn a_reversed_batch_cannot_replace_the_current_markers() {
    let text = Text::from_lines(&[&[0xd83d, 0xde00, 120]]).unwrap();
    let state = EditorState::new(text, EditorSelection::single(0, 0)).unwrap();
    let diagnostic = |range| Arc::new(Diagnostic::new(range, Severity::Warning, vec![0xd800]));
    let installed = set_diagnostics(&state, vec![diagnostic(1..2)])
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    let reversed = std::ops::Range { start: 2, end: 1 };
    assert!(
        set_diagnostics(&installed, vec![diagnostic(0..1), diagnostic(reversed)])
            .unwrap()
            .apply(&installed)
            .is_err()
    );
    let markers = diagnostic_markers(&installed).unwrap();
    assert_eq!(markers.len(), 1);
    assert_eq!(
        markers.iter(0).next().map(|mark| (mark.from, mark.to)),
        Some((1, 2))
    );
}
