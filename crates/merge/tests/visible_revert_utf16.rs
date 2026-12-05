//! Replay SHA-512-verified Merge 6.13.0 controls with controlled geometry.

use std::sync::{Arc, Mutex};

use codemirror_merge::{
    DiffConfig, MergePaneGeometry, MergeSpacer, Side, Utf16MergeSession, Utf16RevertControlId,
};
use codemirror_state::{
    EditError, Transaction,
    utf16::{
        ChangePermission, ChangeSet, ChangeSpec, EditorSelection, EditorState, StateConfig, Text,
        TextInput, TransactionChanges, TransactionFilterResult, TransactionSpec,
    },
};
use codemirror_view::view::utf16::TransactionStep;
use serde_json::{Value, from_value, json};

const SIDES: [Side; 2] = [Side::A, Side::B];

fn pos(value: &Value) -> usize {
    from_value(value.clone()).unwrap()
}

fn unpack(value: &Value) -> Vec<Vec<u16>> {
    from_value::<Vec<(Vec<u16>, usize)>>(value.clone())
        .unwrap()
        .into_iter()
        .flat_map(|(line, n)| std::iter::repeat_n(line, n))
        .collect()
}

fn unpack_changes(value: &Value) -> Value {
    json!(
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|row| { json!([row[0], row[1], row[2], row[3], unpack(&row[4])]) })
            .collect::<Vec<_>>()
    )
}

fn changes(set: &ChangeSet) -> Value {
    json!(
        set.iter_changes(true)
            .map(|(a, b, insert)| { json!([a.start, a.end, b.start, b.end, insert.to_lines()]) })
            .collect::<Vec<_>>()
    )
}

#[derive(Default)]
struct Probe {
    mode: String,
    proposals: Vec<Value>,
}

fn make_state(value: &Value, sep: &Value, probe: Arc<Mutex<Probe>>) -> EditorState {
    let lines = unpack(value);
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let sep: Vec<u16> = from_value(sep.clone()).unwrap();
    let observed = probe.clone();
    let config = StateConfig::new(&sep, false)
        .with_change_filter(move |_, plan| {
            let mut probe = observed.lock().unwrap();
            probe.proposals.push(changes(&plan.changes));
            if plan.is_user_event("revert") && probe.mode == "reject" {
                ChangePermission::Reject
            } else {
                ChangePermission::Allow
            }
        })
        .with_transaction_filter(move |state, mut plan| {
            if plan.is_user_event("revert") && probe.lock().unwrap().mode == "rewrite" {
                plan.changes = state.changes(&[ChangeSpec {
                    range: 1..1,
                    insert: TextInput::Units(&[0xdfff, u16::from(b'!')]),
                }])?;
            }
            Ok(TransactionFilterResult::Transaction(plan))
        });
    EditorState::new_with_config(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        config,
    )
    .unwrap()
}

fn doc_height(spacers: &[MergeSpacer], before: impl Fn(&MergeSpacer) -> bool) -> f64 {
    spacers
        .iter()
        .filter(|s| before(s))
        .map(|s| s.height.max(0.0))
        .sum()
}

fn spacer_rows(value: &Value) -> Vec<MergeSpacer> {
    from_value::<Vec<(usize, f64, bool)>>(value.clone())
        .unwrap()
        .into_iter()
        .map(|(position, height, after)| MergeSpacer {
            position,
            height,
            after,
        })
        .collect()
}

fn measure(
    session: &mut Utf16MergeSession,
    installed: &mut [Vec<MergeSpacer>; 2],
    row: &Value,
    destination: Option<Side>,
) -> Vec<Utf16RevertControlId> {
    let viewports = [0, 1].map(|i| pos(&row["viewports"][i][0])..pos(&row["viewports"][i][1]));
    let states = SIDES.map(|side| session.state(side).clone());
    let mut queries = Vec::new();
    let mut measure = |installed: &[Vec<MergeSpacer>; 2], i: usize, at| {
        let line = states[i].text().line_at(at)?;
        let top = (line.number - 1) as f64 * 20.0
            + 0.5
            + doc_height(&installed[i], |spacer| spacer.position < at);
        queries.push(json!([i, at, top]));
        Some(top)
    };
    for (i, spacers) in installed.iter().enumerate() {
        assert_eq!(*spacers, spacer_rows(&row["old"][i]));
    }
    let geometry = [0, 1].map(|i| MergePaneGeometry {
        document_top: 0.0,
        content_height: states[i].text().line_count() as f64 * 20.0
            + doc_height(&installed[i], |_| true),
        viewport_start: viewports[i].start,
        spacers: &installed[i],
    });
    let updates = session
        .plan_alignment(geometry, |side, at| {
            measure(installed, usize::from(side == Side::B), at)
        })
        .unwrap();
    for (i, (old, new)) in installed.iter_mut().zip(updates).enumerate() {
        if let Some(new) = new {
            *old = new;
        }
        assert_eq!(*old, spacer_rows(&row["spacers"][i]));
    }
    let plan = session
        .update_revert_controls(viewports, |at| measure(installed, 0, at))
        .unwrap();
    assert_eq!(json!(queries), row["queries"]);
    let visible: Vec<_> = plan
        .iter()
        .map(|control| {
            assert_eq!(Some(control.destination), destination);
            json!([
                control.chunk,
                control.previous.map_or(-1, |i| i as isize),
                control.positions[0],
                control.positions[1],
                control.top,
                if control.points_left { "⇜" } else { "⇝" }
            ])
        })
        .collect();
    assert_eq!(json!(visible), row["visible"]);
    for (i, old) in states.iter().enumerate() {
        assert!(session.state(SIDES[i]).same_snapshot(old));
    }
    plan.into_iter().map(|control| control.id).collect()
}

fn check_step(
    session: &Utf16MergeSession,
    installed: &mut [Vec<MergeSpacer>; 2],
    peer_before: &[EditorState; 2],
    step: Option<TransactionStep>,
    row: &Value,
) {
    if let Some(step) = step {
        let accepted = &row["accepted"];
        let tx = step.transaction();
        let side = pos(&accepted["side"]);
        assert!(step.start().same_snapshot(&peer_before[side]));
        assert!(tx.state.same_snapshot(session.state(SIDES[side])));
        assert!(
            session
                .state(SIDES[1 - side])
                .same_snapshot(&peer_before[1 - side])
        );
        assert_eq!(
            changes(step.changes()),
            unpack_changes(&accepted["changes"])
        );
        assert_eq!(
            json!(tx.annotation(Transaction::user_event_annotation())),
            accepted["event"]
        );
        assert_eq!(
            tx.inverse.apply(tx.state.text()).unwrap(),
            *step.start().text()
        );
        installed[side].retain_mut(|spacer| {
            if let Some(mapped) = spacer.map_utf16(step.changes().desc()) {
                *spacer = mapped;
                true
            } else {
                false
            }
        });
    } else {
        assert!(row["accepted"].is_null());
        for (i, pane) in peer_before.iter().enumerate() {
            assert!(session.state(SIDES[i]).same_snapshot(pane));
        }
    }
    for (i, side) in SIDES.into_iter().enumerate() {
        assert_eq!(
            session.state(side).text().to_lines(),
            unpack(&row["docs"][i])
        );
    }
    let chunks: Vec<_> = session
        .chunks()
        .iter()
        .map(|chunk| {
            let [a, b] = SIDES.map(|side| chunk.range(side));
            [a.start, a.end, b.start, b.end]
        })
        .collect();
    assert_eq!(json!(chunks), row["chunks"]);
}

#[test]
fn visible_controls_follow_pinned_measurement_reuse_and_clicks() {
    let mut lines = include_str!("fixtures/merge_visible_revert_utf16.jsonl").lines();
    let receipt: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    assert!(
        receipt["pins"]
            .as_array()
            .unwrap()
            .iter()
            .any(|pin| pin["name"] == "@codemirror/merge" && pin["version"] == "6.13.0")
    );
    for line in lines {
        let case: Value = serde_json::from_str(line).unwrap();
        let probe = Arc::new(Mutex::new(Probe::default()));
        let [a, b] =
            [0, 1].map(|i| make_state(&case["lines"][i], &case["separator"][i], probe.clone()));
        let mut session = Utf16MergeSession::new(a, b, DiffConfig::default());
        let mut destination = Some(Side::B);
        session.set_revert_control_destination(destination);
        let mut installed = [Vec::new(), Vec::new()];
        let mut buttons = Vec::new();
        for row in case["trace"].as_array().unwrap() {
            let mut ids = Vec::new();
            if let Some(config) = row.get("config") {
                if let Some(orientation) = config.get("orientation") {
                    session.set_revert_control_orientation(if orientation == "b-a" {
                        Side::B
                    } else {
                        Side::A
                    });
                }
                if let Some(controls) = config.get("revertControls") {
                    destination = match controls.as_str() {
                        Some("a-to-b") => Some(Side::B),
                        Some("b-to-a") => Some(Side::A),
                        None => None,
                        _ => unreachable!(),
                    };
                    session.set_revert_control_destination(destination);
                }
            } else if row.get("measure").is_some() {
                ids = measure(&mut session, &mut installed, row, destination);
            } else {
                let before = SIDES.map(|side| session.state(side).clone());
                let step = if let Some(edit) = row.get("edit") {
                    let units: Vec<u16> = from_value(edit[2].clone()).unwrap();
                    Some(
                        session
                            .dispatch(
                                Side::A,
                                &[TransactionSpec {
                                    changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                                        range: pos(&edit[0])..pos(&edit[1]),
                                        insert: TextInput::Units(&units),
                                    }])),
                                    user_event: Some("input"),
                                    ..TransactionSpec::default()
                                }],
                            )
                            .unwrap(),
                    )
                } else {
                    let click = &row["click"];
                    probe.lock().unwrap().mode = click[2].as_str().unwrap().to_owned();
                    let controls: &Vec<_> = &buttons[pos(&click[0])];
                    let step = session
                        .click_revert_control(&controls[pos(&click[1])])
                        .unwrap();
                    assert_eq!(json!(step.is_some()), row["handled"]);
                    step
                };
                let mut probe = probe.lock().unwrap();
                let expected = if row["proposal"].is_null() {
                    vec![]
                } else {
                    vec![unpack_changes(&row["proposal"])]
                };
                assert_eq!(std::mem::take(&mut probe.proposals), expected);
                check_step(&session, &mut installed, &before, step, row);
            }
            buttons.push(ids);
        }
    }
}

#[test]
fn native_guards_keep_mounted_ids_on_failed_refresh_and_reject_foreign_ids() {
    let probe = Arc::new(Mutex::new(Probe::default()));
    let a = make_state(
        &json!([[[65], 1], [[120], 3], [[65], 1]]),
        &json!([10]),
        probe.clone(),
    );
    let b = make_state(
        &json!([[[66], 1], [[120], 3], [[66], 1]]),
        &json!([10]),
        probe.clone(),
    );
    let lens = [a.text().len(), b.text().len()];
    let full = || lens.map(|len| 0..len);
    let mut session = Utf16MergeSession::new(a.clone(), b.clone(), DiffConfig::default());
    let mut other = Utf16MergeSession::new(a, b, DiffConfig::default());
    for merge in [&mut session, &mut other] {
        merge.set_revert_control_destination(Some(Side::B));
    }
    let controls = session
        .update_revert_controls(full(), |_| Some(0.5))
        .unwrap();
    assert_eq!(controls.len(), 2);
    other.update_revert_controls(full(), |_| Some(0.5)).unwrap();
    assert!(
        other
            .click_revert_control(&controls[0].id)
            .unwrap()
            .is_none()
    );
    assert!(probe.lock().unwrap().proposals.is_empty());
    for (start, end) in [(0, lens[1] + 1), (2, 1)] {
        assert!(
            session
                .update_revert_controls([0..lens[0], start..end], |_| unreachable!())
                .is_none()
        );
    }
    for invalid in [None, Some(f64::INFINITY), Some(f64::NAN)] {
        assert!(
            session
                .update_revert_controls(full(), |at| if at == 0 { Some(2.5) } else { invalid })
                .is_none()
        );
    }
    let refreshed = session
        .update_revert_controls(full(), |_| Some(3.5))
        .unwrap();
    assert_eq!(
        [refreshed[0].previous, refreshed[1].previous],
        [Some(0), Some(1)]
    );
    let snapshot_action = session.revert_action(0, Side::B).unwrap();
    let selection = EditorSelection::single(1, 1);
    session
        .dispatch(
            Side::A,
            &[TransactionSpec {
                selection: Some(&selection),
                ..TransactionSpec::default()
            }],
        )
        .unwrap();
    assert_eq!(
        session.revert(&snapshot_action).unwrap_err(),
        EditError::MismatchedSnapshot
    );
    assert!(
        session
            .click_revert_control(&controls[0].id)
            .unwrap()
            .unwrap()
            .transaction()
            .doc_changed()
    );
    session.set_revert_control_destination(Some(Side::B));
    assert!(
        session
            .click_revert_control(&controls[1].id)
            .unwrap()
            .is_none()
    );
}
