use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use codemirror_rs::{
    Assoc,
    lint::{
        Severity,
        utf16::batch::{
            Action, Diagnostic,
            hover::{
                TooltipHide, lint_hover_tooltip, plan_lint_tooltip_at, tooltip_filter,
                tooltip_hide_on,
            },
            set_diagnostics,
            workers::LintRun,
        },
    },
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig,
        StateUpdate, Text, TextInput, TransactionPlan,
    },
    view::utf16::tooltips::{
        HoverPointer, HoverSession, HoverSide, HoverTarget, TooltipId, close_hover_tooltips,
        get_tooltip,
    },
};
use serde_json::{Value, json};

fn at(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn replays_the_pinned_lossless_body_hover_with_live_actions() {
    let mut fixture = include_str!("fixtures/lint_unit_body_hover.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = fixture.next().unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(header["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let actions = Arc::new(Mutex::new(Vec::new()));
    let hides = Arc::new(Mutex::new(Vec::new()));
    let mut diagnostics: Vec<_> = header["specs"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(id, spec)| {
            let mut diagnostic = Diagnostic::new(
                at(&spec[0])..at(&spec[1]),
                Severity::Warning,
                serde_json::from_value(spec[2].clone()).unwrap(),
            );
            let actions = actions.clone();
            diagnostic.actions.push(Action::new(
                serde_json::from_value(spec[3].clone()).unwrap(),
                move |state, range| {
                    actions.lock().unwrap().push([id, range.start, range.end]);
                    let mut plan = empty_plan(state);
                    plan.selection = Some(EditorSelection::single(range.start, range.end));
                    Ok(plan)
                },
            ));
            Arc::new(diagnostic)
        })
        .collect();
    diagnostics.push(Arc::new(diagnostics[0].as_ref().clone()));
    let [keep, defer, hide]: [TooltipHide; 3] =
        [("keep", Some(false)), ("defer", None), ("hide", Some(true))].map(|(name, decision)| {
            let hides = hides.clone();
            Arc::new(move |_: &StateUpdate<'_>, range: Range<usize>| {
                hides
                    .lock()
                    .unwrap()
                    .push(json!([name, range.start, range.end]));
                decision
            }) as TooltipHide
        });
    let policy = Compartment::new();
    let filter = Compartment::new();
    let new_state = || {
        EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            Extension::group([
                StateConfig::new(&[124, 124], false).into(),
                policy.of(Extension::default()),
                filter.of(Extension::default()),
            ]),
        )
        .unwrap()
    };
    let mut state = new_state();
    let mut case = String::new();
    let mut rendered = HashMap::new();
    let clock = Instant::now();
    let source = lint_hover_tooltip();
    for row in fixture {
        if row["name"] != case {
            state = new_state();
            rendered.clear();
            row["name"].as_str().unwrap().clone_into(&mut case);
        }
        let op = &row["op"];
        let label = format!("{case}/{op}");
        let changes = row["changes"].as_array().map(|edit| {
            let units: Vec<u16> = serde_json::from_value(edit[2].clone()).unwrap();
            ChangeSet::of(
                state.text().len(),
                [Change::new(
                    at(&edit[0])..at(&edit[1]),
                    state.to_text(&units).unwrap(),
                )],
            )
            .unwrap()
        });
        let mut plan = empty_plan(&state);
        let mut dispatch = true;
        match op[0].as_str().unwrap() {
            "open" => {
                let side = if op[2] == -1 {
                    Assoc::Before
                } else {
                    Assoc::After
                };
                if let Some(hover) = plan_lint_tooltip_at(&state, at(&op[1]), side).unwrap() {
                    let (id, effect) = hover.show();
                    let index = rendered.len();
                    assert!(rendered.insert(id, (index, hover)).is_none());
                    plan.effects.push(effect);
                } else {
                    dispatch = false;
                }
            }
            "set" => {
                plan = set_diagnostics(
                    &state,
                    op[1]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|id| diagnostics[at(id)].clone())
                        .collect(),
                )
                .unwrap();
            }
            "close" => plan.effects.push(source.close()),
            "all" => plan.effects.push(close_hover_tooltips()),
            "select" => plan.selection = Some(EditorSelection::single(at(&op[1]), at(&op[1]))),
            "edit" => (),
            "policy" => plan.effects.push(policy.reconfigure(Extension::group(
                op[1].as_array().unwrap().iter().map(|name| {
                    tooltip_hide_on(match name.as_str().unwrap() {
                        "keep" => keep.clone(),
                        "defer" => defer.clone(),
                        "hide" => hide.clone(),
                        _ => unreachable!(),
                    })
                }),
            ))),
            "filter" => {
                let copy = diagnostics[4].clone();
                let cross = diagnostics[3].clone();
                let empty = op[1] == "empty";
                plan.effects
                    .push(filter.reconfigure(tooltip_filter(Arc::new(move |rows, _| {
                        if empty {
                            Vec::new()
                        } else {
                            vec![
                                rows[1].clone(),
                                copy.clone(),
                                rows[0].clone(),
                                cross.clone(),
                            ]
                        }
                    }))));
            }
            "press" => {
                let active = source.active(&state).unwrap();
                let (_, hover) = rendered.get_mut(&active.tooltips()[0].id()).unwrap();
                let now = clock + Duration::from_millis(op[2].as_u64().unwrap());
                if let Some(action) = hover.plan_action(&state, at(&op[1]), 0, now).unwrap() {
                    plan = action;
                } else {
                    dispatch = false;
                }
            }
            _ => panic!("{label}"),
        }
        if let Some(changes) = changes {
            plan.changes = changes;
        }
        if dispatch {
            state = plan.apply(&state).unwrap().state;
        }
        let active = source.active(&state);
        assert_eq!(json!(active.is_some()), row["installed"], "{label}");
        let sections = active.as_ref().map_or(&[][..], |hover| {
            assert!(!hover.is_locked(), "{label}");
            hover.tooltips()
        });
        let host = get_tooltip(&state, TooltipId::HOVER_HOST).map(|host| host.sections.unwrap());
        assert_eq!(
            host.as_deref().map(Vec::as_slice),
            (!sections.is_empty()).then_some(sections),
            "{label}"
        );
        let tip = sections.first().map(|tip| {
            assert_eq!(sections.len(), 1, "{label}");
            let (index, hover) = &rendered[&tip.id()];
            let rows: Vec<_> = hover
                .tooltip()
                .diagnostics
                .iter()
                .map(|d| json!([d.message, d.actions[0].name]))
                .collect();
            json!([index, tip.pos, tip.end, tip.above, tip.arrow, rows])
        });
        let selection = state.selection().main();
        let actual = json!([
            tip,
            [selection.anchor(), selection.head()],
            std::mem::take(&mut *hides.lock().unwrap()),
            std::mem::take(&mut *actions.lock().unwrap())
        ]);
        assert_eq!(
            actual,
            json!([row["tip"], row["selection"], row["hides"], row["actions"]]),
            "{label}"
        );
    }
}

#[test]
fn only_a_current_worker_publication_dismisses_the_body_hover() {
    let mut state = EditorState::new(
        Text::from_lines(&[&[120], &[0xd800]]).unwrap(),
        EditorSelection::single(0, 0),
    )
    .unwrap();
    let diagnostic = Arc::new(Diagnostic::new(2..3, Severity::Warning, vec![0xd800]));
    state = set_diagnostics(&state, vec![diagnostic])
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    let stale = LintRun::start(&state).unwrap().unwrap().finish(Vec::new());
    let (id, open) = plan_lint_tooltip_at(&state, 2, Assoc::After)
        .unwrap()
        .unwrap()
        .show();
    let mut show = empty_plan(&state);
    show.effects.push(open);
    state = show.apply(&state).unwrap().state;
    let changes =
        ChangeSet::of(3, [Change::new(0..1, Text::from_lines(&[&[121]]).unwrap())]).unwrap();
    let mut edit = TransactionPlan::new(changes);
    edit.effects = stale.effects.clone();
    state = edit.apply(&state).unwrap().state;
    state = stale.apply(&state).unwrap().state;
    assert_eq!(
        lint_hover_tooltip().active(&state).unwrap().tooltips()[0].id(),
        id
    );
    let clear = LintRun::start(&state).unwrap().unwrap().finish(Vec::new());
    state = clear.apply(&state).unwrap().state;
    assert!(
        lint_hover_tooltip()
            .active(&state)
            .unwrap()
            .tooltips()
            .is_empty()
    );
}

#[test]
fn timed_body_source_publishes_only_a_current_view_request() {
    let mut state = EditorState::new(
        Text::from_lines(&[&[120], &[0xd83d, 0xde00, 0xd800]]).unwrap(),
        EditorSelection::single(0, 0),
    )
    .unwrap();
    let diagnostic = Arc::new(Diagnostic::new(2..5, Severity::Warning, vec![0xd800]));
    state = set_diagnostics(&state, vec![diagnostic.clone()])
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    let now = Instant::now();
    let mut session = HoverSession::default();
    let pointer = HoverPointer {
        position: Some(3),
        range_position: Some(3),
        over_tooltip: None,
    };
    session.pointer_move(&state, now, pointer, |_| panic!("no active hover to close"));
    let hit = |pos| {
        Some(HoverTarget {
            pos,
            side: HoverSide::After,
        })
    };
    let first = now + Duration::from_millis(300);
    let stale = session.poll(&state, first, hit(3)).unwrap();
    assert!(session.defer(stale));
    let stale_plan = plan_lint_tooltip_at(&state, 3, Assoc::After)
        .unwrap()
        .unwrap();
    let edit = ChangeSet::of(
        5,
        [Change::new(0..0, Text::from_lines(&[&[0xdc00]]).unwrap())],
    )
    .unwrap();
    state = state.update(&edit, None).unwrap().state;
    session.view_updated(&state, first);
    assert!(stale_plan.complete(&state, &mut session, stale).is_none());
    let at = first + Duration::from_millis(20);
    let fresh = session.poll(&state, at, hit(4)).unwrap();
    let current_plan = plan_lint_tooltip_at(&state, 4, Assoc::After)
        .unwrap()
        .unwrap();
    let (id, effect) = current_plan.complete(&state, &mut session, fresh).unwrap();
    let mut open = empty_plan(&state);
    open.effects.push(effect);
    state = open.apply(&state).unwrap().state;
    session.view_updated(&state, at);
    assert!(current_plan.complete(&state, &mut session, fresh).is_none());
    assert!(Arc::ptr_eq(
        &current_plan.tooltip().diagnostics[0],
        &diagnostic
    ));
    let host = get_tooltip(&state, TooltipId::HOVER_HOST).unwrap();
    let sections = host.sections.unwrap();
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].id(), id);
    assert_eq!((sections[0].pos, sections[0].end), (3, Some(6)));
}

fn empty_plan(state: &EditorState) -> TransactionPlan {
    TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap())
}
