//! Replay SHA-512-verified Merge 6.13.0 and State 6.7.6 coordinates and edits.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_merge::{DiffConfig, Side, Utf16Chunk, Utf16MergeSession};
use codemirror_state::{
    EditError, RangeTouch, Transaction as ByteTransaction,
    utf16::{
        ChangePermission, ChangeSpec, EditorSelection, EditorState, StateConfig, Text, TextInput,
        TransactionChanges, TransactionFilterResult, TransactionSpec,
    },
};
use codemirror_view::view::utf16::{EditorView, TransactionStep};
use serde_json::{Value, from_value, json};

const SIDES: [Side; 2] = [Side::A, Side::B];
const FIXTURE: &str = include_str!("fixtures/merge_utf16_session.jsonl");

fn unpack(lines: &Value) -> Vec<Vec<u16>> {
    let packed: Vec<(Vec<u16>, usize)> = from_value(lines.clone()).unwrap();
    packed
        .into_iter()
        .map(|(units, n)| units.repeat(n))
        .collect()
}

fn make_state(doc: &Value, separator: &[u16], side: Side) -> EditorState {
    let expected = unpack(doc);
    let doc = Text::from_lines(&expected.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let config = StateConfig::new(separator, false)
        .with_change_filter(move |state, plan| {
            if side == Side::A && plan.is_user_event("input.split") {
                ChangePermission::Protect(
                    std::iter::once(state.text().line(3).unwrap().range).collect(),
                )
            } else if side == Side::B
                && plan.is_user_event("revert")
                && plan.changes.desc().touches_range(0..1) != RangeTouch::None
            {
                ChangePermission::Reject
            } else {
                ChangePermission::Allow
            }
        })
        .with_transaction_filter(move |state, mut plan| {
            if side == Side::A && plan.is_user_event("input.rewrite") {
                plan.changes = state.changes(&[ChangeSpec {
                    range: 1..1,
                    insert: TextInput::Units(&[0xdfff, b'!' as u16]),
                }])?;
                plan.selection = Some(EditorSelection::single(3, 3));
            }
            Ok(TransactionFilterResult::Transaction(plan))
        });
    EditorState::new_with_config(TextInput::Text(&doc), EditorSelection::single(0, 0), config)
        .unwrap()
}

fn snapshot(chunks: &[Utf16Chunk]) -> Value {
    json!(chunks.iter().map(|chunk| {
        let [a, b] = SIDES.map(|side| chunk.range(side));
        json!({
            "range": [a.start, a.end, b.start, b.end],
            "end": SIDES.map(|side| chunk.end(side)),
            "relative": chunk.changes().iter().map(|ch| [ch.a.start, ch.a.end, ch.b.start, ch.b.end]).collect::<Vec<_>>(),
            "absolute": chunk.absolute_changes().map(|ch| [ch.a.start, ch.a.end, ch.b.start, ch.b.end]).collect::<Vec<_>>(),
            "precise": chunk.precise(),
        })
    }).collect::<Vec<_>>())
}

fn assert_accepted(step: &TransactionStep, row: &Value) {
    let changes = &row["changes"];
    let mut actual = step.changes().iter_changes(true);
    for expected in changes.as_array().unwrap() {
        let (a, b, insert) = actual.next().unwrap();
        assert_eq!(
            json!([a.start, a.end, b.start, b.end]).as_array().unwrap(),
            &expected.as_array().unwrap()[..4]
        );
        assert_eq!(insert.to_lines(), unpack(&expected[4]));
    }
    assert!(actual.next().is_none());
    let tr = step.transaction();
    let selection = tr.state.selection().main();
    assert_eq!(
        json!([selection.anchor(), selection.head()]),
        row["selection"]
    );
    assert_eq!(
        json!(tr.annotation(ByteTransaction::user_event_annotation())),
        row["event"]
    );
    assert_eq!(
        &tr.inverse.apply(tr.state.text()).unwrap(),
        step.start().text()
    );
}

fn assert_snapshot(states: [&EditorState; 2], chunks: &[Utf16Chunk], row: &Value) {
    for (i, state) in states.into_iter().enumerate() {
        assert_eq!(state.text().to_lines(), unpack(&row["docs"][i]));
    }
    assert_eq!(snapshot(chunks), row["chunks"]);
}

#[test]
fn pinned_session_replays_exact_accepted_steps_and_retained_coordinates() {
    for line in FIXTURE.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let [a, b] = [0, 1].map(|i| {
            let sep: Vec<u16> = from_value(row["separators"][i].clone()).unwrap();
            make_state(&row["initial"]["docs"][i], &sep, SIDES[i])
        });
        let mut session = Utf16MergeSession::new(a, b, DiffConfig::default());
        let mut retained = Vec::new();
        let mut previous = &row["initial"];
        for update in row["updates"].as_array().unwrap() {
            let side = SIDES[usize::try_from(update["side"].as_u64().unwrap()).unwrap()];
            let old_states = SIDES.map(|side| session.state(side).clone());
            let old_chunks = session.chunks().to_vec();
            let stale = session.revert_action(0, side.other()).unwrap();
            retained.push((old_states, old_chunks, previous));
            let (old_states, old_chunks, _) = retained.last().unwrap();
            if let Some(index) = update.get("revert") {
                let action = session
                    .revert_action(from_value(index.clone()).unwrap(), side)
                    .unwrap();
                assert_accepted(&session.revert(&action).unwrap(), &update["accepted"][0]);
            } else {
                let mut view = EditorView::new(session.state(side).clone());
                let mut steps = Vec::new();
                for (i, edit) in update["edits"].as_array().unwrap().iter().enumerate() {
                    let selection = edit.get("selection").map(|v| {
                        let pos = from_value(v.clone()).unwrap();
                        EditorSelection::single(pos, pos)
                    });
                    let changes = edit["changes"].as_array().unwrap();
                    let inserts = changes
                        .iter()
                        .map(|ch| from_value::<Vec<u16>>(ch["insert"].clone()).unwrap())
                        .collect::<Vec<_>>();
                    let changes = changes
                        .iter()
                        .zip(&inserts)
                        .map(|(ch, units)| ChangeSpec {
                            range: from_value(ch["from"].clone()).unwrap()
                                ..from_value(ch["to"].clone()).unwrap(),
                            insert: TextInput::Units(units),
                        })
                        .collect::<Vec<_>>();
                    let step = view
                        .dispatch(&[TransactionSpec {
                            changes: Some(TransactionChanges::Specs(&changes)),
                            selection: selection.as_ref(),
                            user_event: edit["event"].as_str(),
                            ..TransactionSpec::default()
                        }])
                        .unwrap();
                    assert_accepted(&step.transactions()[0], &update["accepted"][i]);
                    steps.push(step);
                }
                session
                    .dispatch_batch(side, steps.iter().flat_map(|update| update.transactions()))
                    .unwrap();
                assert!(session.state(side).same_snapshot(view.state()));
            }
            assert_eq!(
                session.revert(&stale).unwrap_err(),
                EditError::MismatchedSnapshot
            );
            let peer = usize::from(side == Side::A);
            assert!(session.state(side.other()).same_snapshot(&old_states[peer]));
            assert_snapshot(
                SIDES.map(|side| session.state(side)),
                session.chunks(),
                update,
            );
            let reused = session
                .chunks()
                .iter()
                .map(|chunk| {
                    old_chunks
                        .iter()
                        .position(|old| old.shares_changes_with(chunk))
                        .map_or(-1, |i| i as isize)
                })
                .collect::<Vec<_>>();
            assert_eq!(json!(reused), update["retained"]);
            previous = update;
        }
        for (old_states, old_chunks, row) in retained {
            assert_snapshot(old_states.each_ref(), &old_chunks, row);
        }
    }
}

#[test]
fn rejects_wrong_snapshots_without_publishing_or_refiltering() {
    let calls = Arc::new(AtomicUsize::new(0));
    let make_a = || {
        let calls = calls.clone();
        EditorState::new_with_config(
            TextInput::Units(&[0xd800]),
            EditorSelection::single(0, 0),
            StateConfig::default().with_change_filter(move |_, _| {
                calls.fetch_add(1, Ordering::Relaxed);
                ChangePermission::Allow
            }),
        )
        .unwrap()
    };
    let a = make_a();
    let b = EditorState::new(
        Text::from_lines(&[&[u16::from(b'x')]]).unwrap(),
        EditorSelection::single(0, 0),
    )
    .unwrap();
    let mut session = Utf16MergeSession::new(a.clone(), b.clone(), DiffConfig::default());
    let other = Utf16MergeSession::new(a.clone(), b.clone(), DiffConfig::default());
    let action = session.revert_action(0, Side::A).unwrap();
    assert_eq!(
        session.revert_action(1, Side::A).unwrap_err(),
        EditError::InvalidRange
    );
    assert_eq!(
        session
            .revert(&other.revert_action(0, Side::A).unwrap())
            .unwrap_err(),
        EditError::MismatchedSnapshot
    );
    let same_text = make_a();
    let wrong = TransactionStep::apply(same_text.prepare_transaction(&[]).unwrap()).unwrap();
    assert_eq!(
        session.dispatch_batch(Side::A, [&wrong]),
        Err(EditError::MismatchedSnapshot)
    );
    let spec = TransactionSpec {
        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
            range: 1..1,
            insert: TextInput::Units(&[0xdc00]),
        }])),
        ..TransactionSpec::default()
    };
    let first = TransactionStep::apply(a.prepare_transaction(&[spec]).unwrap()).unwrap();
    let old_chunk = session.chunks()[0].clone();
    assert_eq!(
        session.dispatch_batch(Side::A, [&first, &wrong]),
        Err(EditError::MismatchedSnapshot)
    );
    assert!(session.state(Side::A).same_snapshot(&a));
    assert!(session.state(Side::B).same_snapshot(&b));
    assert!(old_chunk.shares_changes_with(&session.chunks()[0]));
    session.dispatch_batch(Side::A, []).unwrap();
    // An empty batch or a failed batch did not invalidate this action.
    assert!(session.revert(&action).unwrap().transaction().doc_changed());
    assert_eq!(calls.load(Ordering::Relaxed), 3);

    let mut session = Utf16MergeSession::new(a, b, DiffConfig::default());
    let action = session.revert_action(0, Side::A).unwrap();
    session.dispatch_batch(Side::A, [&first]).unwrap();
    assert_eq!(
        calls.load(Ordering::Relaxed),
        3,
        "accepted step was not filtered again"
    );
    assert_eq!(
        session.revert(&action).unwrap_err(),
        EditError::MismatchedSnapshot
    );
    let action = session.revert_action(0, Side::A).unwrap();
    let edit = session
        .dispatch(
            Side::B,
            &[TransactionSpec {
                selection: Some(&EditorSelection::single(1, 1)),
                ..TransactionSpec::default()
            }],
        )
        .unwrap();
    assert!(!edit.transaction().doc_changed());
    assert_eq!(
        session.revert(&action).unwrap_err(),
        EditError::MismatchedSnapshot
    );
    assert_eq!(
        calls.load(Ordering::Relaxed),
        3,
        "stale reverts did not run filters"
    );
}
