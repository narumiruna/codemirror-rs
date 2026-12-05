use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use codemirror_rs::{
    lint::{
        Severity,
        utf16::batch::{
            Action, Diagnostic, SET_DIAGNOSTICS_EFFECT,
            hover::{
                LintTooltip, LintTooltipPlan, active_navigation_hover, navigation_hover_hide_on,
                tooltip_filter,
            },
            set_diagnostics,
        },
    },
    utf16::{
        CandidateFilterResult, ChangeSet, ChangeSpec, Compartment, EditorSelection, EditorState,
        Extension, SelectionRange, StateConfig, TextInput, TransactionPlan, TransactionSpec,
        command_keys::{CommandHostAction, CommandKeyDispatcher},
        setup::basic_setup,
        view::{
            EditorView,
            keymap::{KeyEvent, KeyPlatform},
            update_listener,
        },
    },
};
use serde_json::{Value, json};

type Diagnostics = Arc<Vec<Arc<Diagnostic>>>;

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn lint_config(kind: &str, diagnostics: &Diagnostics) -> Extension {
    if kind == "off" {
        return Extension::group([]);
    }
    let empty = kind == "empty";
    let diagnostics = diagnostics.clone();
    let rows = tooltip_filter(Arc::new(move |rows, state| {
        if empty {
            Vec::new()
        } else if Arc::ptr_eq(&rows[0], &diagnostics[0]) {
            let first = if state.selection().main().head() == 8 {
                1
            } else {
                6
            };
            vec![diagnostics[first].clone(), diagnostics[0].clone()]
        } else {
            rows
        }
    }));
    match kind {
        "keep" | "hide" => {
            let hide = kind == "hide";
            Extension::group([
                rows,
                navigation_hover_hide_on(Arc::new(move |_, _| Some(hide))),
            ])
        }
        _ => rows,
    }
}

#[test]
fn replay_pinned_f8_hover_in_chrome() {
    for line in include_str!("fixtures/utf16_basic_setup_lint_hover.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let doc: Vec<u16> = serde_json::from_value(row["doc"].clone()).unwrap();
        let calls = Arc::new(Mutex::new(Vec::<[usize; 3]>::new()));
        let mut diagnostics: Vec<_> = row["specs"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(id, spec)| {
                let mut diagnostic = Diagnostic::new(
                    number(&spec[0])..number(&spec[1]),
                    Severity::Warning,
                    serde_json::from_value(spec[2].clone()).unwrap(),
                );
                let calls = calls.clone();
                diagnostic.actions.push(Action::new(
                    vec![70, 105, 120, 0xd800],
                    move |state, range| {
                        calls.lock().unwrap().push([id, range.start, range.end]);
                        Ok(TransactionPlan::new(ChangeSet::of(state.text().len(), [])?))
                    },
                ));
                Arc::new(diagnostic)
            })
            .collect();
        diagnostics.push(Arc::new((*diagnostics[0]).clone()));
        let diagnostics = Arc::new(diagnostics);
        let setup = Compartment::new();
        let lint = Compartment::new();
        let mode = Arc::new(Mutex::new(String::new()));
        let filter = StateConfig::default().with_candidate_filter({
            let mode = mode.clone();
            let lint = lint.clone();
            let diagnostics = diagnostics.clone();
            move |candidate| {
                use CandidateFilterResult::{Keep, Replace};
                let start = candidate.start();
                let proposed = candidate.plan();
                let mut plan = TransactionPlan::new(ChangeSet::of(start.text().len(), [])?);
                let mode = mode.lock().unwrap();
                if proposed.selection.is_some() && proposed.scroll_into_view {
                    match mode.as_str() {
                        "move" => plan.selection = Some(EditorSelection::single(8, 8)),
                        "dropSelection" => (),
                        "replace" | "miss" => plan.effects.push(SET_DIAGNOSTICS_EFFECT.of(vec![
                            diagnostics[if *mode == "replace" { 5 } else { 4 }].clone(),
                        ])),
                        "removeLint" => plan.effects.push(lint.reconfigure(Extension::group([]))),
                        "shrink" => {
                            plan.changes = start.changes(&[ChangeSpec {
                                range: 0..start.text().len(),
                                insert: TextInput::Units(&[]),
                            }])?
                        }
                        _ => return Ok(Keep),
                    }
                } else if *mode != "dropActivation" || proposed.effects.is_empty() {
                    return Ok(Keep);
                }
                Ok(Replace(plan))
            }
        });
        let txs = Arc::new(Mutex::new(Vec::new()));
        let listen = update_listener({
            let txs = txs.clone();
            move |update| {
                txs.lock()
                    .unwrap()
                    .extend(update.transactions().iter().map(|step| {
                        let tr = step.transaction();
                        json!([
                            step.selection_set(),
                            tr.scroll_into_view,
                            !step.changes().is_empty(),
                            tr.effects.len()
                        ])
                    }));
                Ok(())
            }
        });
        let mut view = EditorView::new(
            EditorState::new_with_extensions(
                TextInput::Units(&doc),
                EditorSelection::single(0, 0),
                Extension::group([
                    setup.of(basic_setup()),
                    lint.of(lint_config("rows", &diagnostics)),
                    filter.into(),
                    listen,
                ]),
            )
            .unwrap(),
        );
        let set = |view: &mut EditorView, list: &Value| {
            let plan = set_diagnostics(
                view.state(),
                list.as_array()
                    .unwrap()
                    .iter()
                    .map(|id| diagnostics[number(id)].clone())
                    .collect(),
            )
            .unwrap();
            view.dispatch(&[plan.as_spec()]).unwrap();
        };
        set(&mut view, &row["initial"]);
        let mut keys = CommandKeyDispatcher::new(KeyPlatform::Mac);
        let mut rendered: Option<(Arc<LintTooltip>, LintTooltipPlan)> = None;
        let event_time = Instant::now();
        for (i, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let op = &step["op"];
            let label = format!("{name}/{i}/{op}");
            txs.lock().unwrap().clear();
            let mut handled = None;
            match op[0].as_str().unwrap() {
                "key" => {
                    op[1]
                        .as_str()
                        .unwrap()
                        .clone_into(&mut mode.lock().unwrap());
                    let result = keys
                        .dispatch(
                            &mut view,
                            "editor",
                            KeyEvent::new("F8", Default::default()),
                            Duration::from_millis(i.try_into().unwrap()),
                            Default::default(),
                        )
                        .unwrap();
                    mode.lock().unwrap().clear();
                    handled = Some(result.key.handled);
                    assert_eq!(
                        result.host_action,
                        (step["fresh"] == true).then_some(CommandHostAction::ShowLintHover),
                        "{label}"
                    );
                    let expected_txs = step["txs"].as_array().unwrap();
                    assert_eq!(result.update.is_some(), !expected_txs.is_empty(), "{label}");
                    assert_eq!(
                        result.lint_hover_update.is_some(),
                        expected_txs.len() == 2,
                        "{label}"
                    );
                    if let Some(hover_update) = &result.lint_hover_update {
                        assert!(
                            hover_update
                                .start_state()
                                .same_snapshot(result.update.as_ref().unwrap().state()),
                            "{label}"
                        );
                        assert!(hover_update.state().same_snapshot(view.state()), "{label}");
                    }
                    let scroll = view.take_scroll_target().map(|target| target.range.head());
                    let expected_scroll =
                        (step["txs"][0][1] == true).then(|| number(&step["selection"][1]));
                    assert_eq!(scroll, expected_scroll, "{label}");
                }
                "select" => {
                    let ranges = op[1]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|r| SelectionRange::new(number(&r[0]), number(&r[1])))
                        .collect();
                    let selection = EditorSelection::new(ranges, number(&op[2])).unwrap();
                    view.dispatch(&[TransactionSpec {
                        selection: Some(&selection),
                        ..Default::default()
                    }])
                    .unwrap();
                }
                "click" => {
                    rendered
                        .as_mut()
                        .unwrap()
                        .1
                        .plan_action(view.state(), number(&op[1]), 0, event_time)
                        .unwrap();
                }
                "edit" => {
                    let units: Vec<_> = op[3].as_str().unwrap().encode_utf16().collect();
                    let change = ChangeSpec {
                        range: number(&op[1])..number(&op[2]),
                        insert: TextInput::Units(&units),
                    };
                    let plan = TransactionPlan::new(view.state().changes(&[change]).unwrap());
                    view.dispatch(&[plan.as_spec()]).unwrap();
                }
                "set" => set(&mut view, &op[1]),
                "lint" | "basic" => {
                    let effect = if op[0] == "lint" {
                        lint.reconfigure(lint_config(op[1].as_str().unwrap(), &diagnostics))
                    } else {
                        setup.reconfigure(if op[1] == true {
                            basic_setup()
                        } else {
                            Extension::group([])
                        })
                    };
                    view.dispatch(&[TransactionSpec {
                        effects: &[effect],
                        ..Default::default()
                    }])
                    .unwrap();
                }
                "noop" => {
                    view.dispatch(&[TransactionSpec::default()]).unwrap();
                }
                _ => panic!("{label}: unknown operation"),
            }
            assert_eq!(json!(handled), step["handled"], "{label}");
            let main = view.state().selection().main();
            assert_eq!(
                json!([main.anchor(), main.head()]),
                step["selection"],
                "{label}"
            );
            assert_eq!(json!(*txs.lock().unwrap()), step["txs"], "{label}");
            let active = active_navigation_hover(view.state()).unwrap();
            let fresh = active.as_ref().is_some_and(|hover| {
                rendered
                    .as_ref()
                    .is_none_or(|(old, _)| !Arc::ptr_eq(hover, old))
            });
            assert_eq!(json!(fresh), step["fresh"], "{label}");
            if fresh || active.is_none() {
                rendered = active.map(|hover| {
                    let actions = hover.bind_actions();
                    (hover, actions)
                });
            }
            let hover = rendered.as_ref().map(|(tooltip, _)| {
                let rows: Vec<_> = tooltip
                    .diagnostics
                    .iter()
                    .map(|row| json!([row.message, row.actions[0].name]))
                    .collect();
                json!([tooltip.range.start, tooltip.range.end, true, rows])
            });
            assert_eq!(json!(hover), step["hover"], "{label}");
            assert_eq!(
                json!(std::mem::take(&mut *calls.lock().unwrap())),
                step["calls"],
                "{label}"
            );
        }
    }
}
