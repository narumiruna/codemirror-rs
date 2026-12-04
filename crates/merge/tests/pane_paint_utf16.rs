//! Replay the side-by-side decoration and gutter sets from pinned Merge 6.13.0.

use std::ops::Range;

use codemirror_merge::{CollapseConfig, DiffConfig, Side, Utf16MergeSession};
use codemirror_state::{
    EditError,
    utf16::{
        ChangePermission, ChangeSpec, EditorSelection, EditorState, StateConfig, Text, TextInput,
        TransactionChanges, TransactionFilterResult, TransactionSpec,
    },
};
use serde_json::{Value, from_value, json};

const SIDES: [Side; 2] = [Side::A, Side::B];

type Edit = (usize, usize, usize, Vec<Vec<u16>>, String);

fn text(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(doc: &Text) -> EditorState {
    let config = StateConfig::default()
        .with_change_filter(|_, plan| {
            if plan.is_user_event("blocked") {
                ChangePermission::Reject
            } else {
                ChangePermission::Allow
            }
        })
        .with_transaction_filter(|state, mut plan| {
            if plan.is_user_event("rewrite") {
                plan.changes = state.changes(&[ChangeSpec {
                    range: 6..7,
                    insert: TextInput::Units(&[u16::from(b'!')]),
                }])?;
            }
            Ok(TransactionFilterResult::Transaction(plan))
        });
    EditorState::new_with_config(TextInput::Text(doc), EditorSelection::single(0, 0), config)
        .unwrap()
}

fn bounds(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn check_frame(session: &Utf16MergeSession, frame: &Value, name: &str) {
    let docs = SIDES.map(|side| session.state(side).text().to_lines());
    assert_eq!(json!(docs), frame["docs"], "{name}: accepted documents");
    let chunks: Vec<_> = session
        .chunks()
        .iter()
        .map(|ch| SIDES.map(|side| bounds(ch.range(side))))
        .collect();
    assert_eq!(json!(chunks), frame["chunks"], "{name}: chunk geometry");
    for (i, side) in SIDES.into_iter().enumerate() {
        for probe in frame["plans"][i].as_array().unwrap() {
            let [from, to]: [usize; 2] = from_value(probe[0].clone()).unwrap();
            let [highlight, gutter]: [bool; 2] = from_value(probe[1].clone()).unwrap();
            let plan = session
                .plan_pane_paint(side, from..to, highlight, gutter)
                .unwrap();
            assert_eq!(plan.side, side);
            let (tag, class) = match plan.side {
                Side::A => ("del", "cm-deletedLine"),
                Side::B => ("ins", "cm-insertedLine"),
            };
            let blocks: Vec<_> = plan
                .blocks
                .into_iter()
                .map(|r| json!([r.start, r.end, tag, class]))
                .collect();
            let gutter_rows: Vec<_> = plan
                .gutter
                .into_iter()
                .map(|pos| (pos, "cm-changedLineGutter"))
                .collect();
            assert_eq!(
                json!({"blocks": blocks, "lines": plan.lines,
                    "text": plan.text.into_iter().map(bounds).collect::<Vec<_>>(), "gutter": gutter_rows}),
                probe[2],
                "{name}: {side:?} {from}..{to}, highlight={highlight}, gutter={gutter}"
            );
        }
    }
}

#[test]
fn panes_match_pinned_decorations_and_gutter_after_accepted_edits() {
    let mut rows = include_str!("fixtures/merge_pane_paint_utf16.jsonl").lines();
    let pins: Value = serde_json::from_str(rows.next().unwrap()).unwrap();
    assert!(
        pins["pins"]
            .as_array()
            .unwrap()
            .iter()
            .any(|pin| { pin["name"] == "@codemirror/merge" && pin["version"] == "6.13.0" })
    );
    for row in rows {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let initial = &row["initial"];
        let docs: [Vec<Vec<u16>>; 2] = from_value(initial["docs"].clone()).unwrap();
        let [a, b] = docs.map(|lines| state(&text(&lines)));
        let config = DiffConfig::default();
        let mut session = if row["collapse"] == true {
            let session = Utf16MergeSession::new_with_collapse(
                a,
                b,
                config,
                CollapseConfig {
                    margin: 0,
                    min_size: 1,
                },
            );
            assert!(
                SIDES
                    .into_iter()
                    .all(|side| session.collapsed_ranges(side).next().is_some())
            );
            session
        } else {
            Utf16MergeSession::new(a, b, config)
        };
        check_frame(&session, initial, name);
        for step in row["steps"].as_array().unwrap() {
            let (side, from, to, insert, event): Edit = from_value(step["edit"].clone()).unwrap();
            let insert = text(&insert);
            let tx = session
                .dispatch(
                    SIDES[side],
                    &[TransactionSpec {
                        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                            range: from..to,
                            insert: TextInput::Text(&insert),
                        }])),
                        user_event: Some(&event),
                        ..TransactionSpec::default()
                    }],
                )
                .unwrap();
            let accepted: Vec<_> = tx
                .changes()
                .iter_changes(true)
                .map(|(a, _, insert)| (a.start, a.end, insert.to_lines()))
                .collect();
            assert_eq!(json!(accepted), step["accepted"], "{name}: {event}");
            check_frame(&session, step, name);
        }
    }
}

#[test]
fn the_viewport_is_checked_against_the_requested_pane_even_without_changes() {
    let doc = Text::from_units(&[0xd83d, 0xde00]).unwrap();
    let session = Utf16MergeSession::new(state(&doc), state(&doc), DiffConfig::default());
    for side in SIDES {
        for invalid in [0..3, Range { start: 2, end: 1 }] {
            assert_eq!(
                session.plan_pane_paint(side, invalid, true, true),
                Err(EditError::InvalidRange)
            );
        }
    }
    let short = Utf16MergeSession::new(state(&Text::default()), state(&doc), DiffConfig::default());
    assert_eq!(
        short.plan_pane_paint(Side::A, 0..2, true, true),
        Err(EditError::InvalidRange)
    );
    assert!(short.plan_pane_paint(Side::B, 1..2, true, true).is_ok());
}
