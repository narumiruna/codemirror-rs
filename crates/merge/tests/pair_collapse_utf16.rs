//! Replay two-pane collapse ranges from the SHA-512-verified Merge 6.13.0.

use codemirror_merge::{CollapseConfig, DiffConfig, Side, Utf16MergeSession};
use codemirror_state::{
    EditError,
    utf16::{
        ChangePermission, ChangeSpec, EditorSelection, EditorState, StateConfig, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use codemirror_view::view::utf16::TransactionStep;
use serde_json::{Value, from_value, json};

const SIDES: [Side; 2] = [Side::A, Side::B];
const FIXTURE: &str = include_str!("fixtures/merge_pair_collapse_utf16.jsonl");

fn collapse(value: &Value) -> Option<CollapseConfig> {
    (!value.is_null()).then(|| CollapseConfig {
        margin: from_value(value["margin"].clone()).unwrap(),
        min_size: from_value(value["minSize"].clone()).unwrap(),
    })
}

fn text(value: &Value) -> Text {
    let lines: Vec<Vec<u16>> = from_value(value.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn snapshot(session: &Utf16MergeSession) -> [Value; 2] {
    SIDES.map(|side| {
        let hidden: Vec<_> = session
            .collapsed_ranges(side)
            .map(|r| [r.start, r.end])
            .collect();
        json!({"doc": session.state(side).text().to_lines(), "hidden": hidden})
    })
}

#[test]
fn pinned_pair_collapse_tracks_stored_lines_and_accepted_edits() {
    for fixture in FIXTURE.lines() {
        let row: Value = serde_json::from_str(fixture).unwrap();
        let [a, b] = [0, 1].map(|i| {
            let separator: Vec<u16> = from_value(row["separators"][i].clone()).unwrap();
            let doc = text(&row["initial"][i]["doc"]);
            let config = StateConfig::new(&separator, false).with_change_filter(|_, plan| {
                if plan.is_user_event("blocked") {
                    ChangePermission::Reject
                } else {
                    ChangePermission::Allow
                }
            });
            EditorState::new_with_config(
                TextInput::Text(&doc),
                EditorSelection::single(0, 0),
                config,
            )
            .unwrap()
        });
        let mut session = if let Some(options) = collapse(&row["options"]) {
            Utf16MergeSession::new_with_collapse(a, b, DiffConfig::default(), options)
        } else {
            Utf16MergeSession::new(a, b, DiffConfig::default())
        };
        assert_eq!(json!(snapshot(&session)), row["initial"], "{}", row["name"]);
        for (i, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let before = SIDES.map(|side| session.state(side).clone());
            let edited = if let Some(expand) = step.get("expand") {
                let [side, at]: [usize; 2] = from_value(expand.clone()).unwrap();
                assert!(session.expand(SIDES[side], at));
                assert!(!session.expand(SIDES[side], at));
                None
            } else if let Some(options) = step.get("collapse") {
                session.reconfigure_collapse(collapse(options));
                None
            } else {
                let edit = &step["edit"];
                let side = SIDES[from_value::<usize>(edit["side"].clone()).unwrap()];
                let changes = edit["transactions"].as_array().unwrap();
                let mut accepted: Vec<TransactionStep> = Vec::new();
                for change in changes {
                    let insert = text(&change["insert"]);
                    let from = from_value(change["from"].clone()).unwrap();
                    let to = from_value(change["to"].clone()).unwrap();
                    let edits = [ChangeSpec {
                        range: from..to,
                        insert: TextInput::Text(&insert),
                    }];
                    let spec = TransactionSpec {
                        changes: Some(TransactionChanges::Specs(&edits)),
                        user_event: change["event"].as_str(),
                        ..TransactionSpec::default()
                    };
                    if changes.len() == 1 {
                        session.dispatch(side, &[spec]).unwrap();
                    } else {
                        let base = accepted
                            .last()
                            .map_or_else(|| session.state(side), |step| &step.transaction().state);
                        let step =
                            TransactionStep::apply(base.prepare_transaction(&[spec]).unwrap())
                                .unwrap();
                        accepted.push(step);
                    }
                }
                if changes.len() > 1 {
                    session.dispatch_batch(side, &accepted).unwrap();
                }
                Some(side)
            };
            for (side, state) in SIDES.into_iter().zip(&before) {
                if Some(side) != edited {
                    assert!(session.state(side).same_snapshot(state));
                }
            }
            assert_eq!(
                json!(snapshot(&session)),
                step["expected"],
                "{} step {i}",
                row["name"]
            );
        }
    }
}

#[test]
fn collapse_only_changes_keep_native_revert_and_batch_guards() {
    let make = |lines: &[&[u16]]| {
        EditorState::new(
            Text::from_lines(lines).unwrap(),
            EditorSelection::single(0, 0),
        )
        .unwrap()
    };
    let a = make(&[&[0xd800], &[97]]);
    let b = make(&[&[0xd800], &[98]]);
    let options = CollapseConfig {
        margin: 0,
        min_size: 0,
    };
    let mut session =
        Utf16MergeSession::new_with_collapse(a.clone(), b, DiffConfig::default(), options);
    let initial = snapshot(&session);
    let action = session.revert_action(0, Side::A).unwrap();
    let changes = [ChangeSpec {
        range: 0..0,
        insert: TextInput::Units(&[0xdc00]),
    }];
    let step = TransactionStep::apply(
        a.prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&changes)),
            ..TransactionSpec::default()
        }])
        .unwrap(),
    )
    .unwrap();
    // The second step has the wrong start. Do not publish even the first map.
    assert_eq!(
        session.dispatch_batch(Side::A, [&step, &step]),
        Err(EditError::MismatchedSnapshot)
    );
    assert_eq!(snapshot(&session), initial);
    assert!(session.state(Side::A).same_snapshot(&a));
    assert!(session.expand(Side::A, 0));
    session.reconfigure_collapse(Some(options));
    session.revert(&action).unwrap();
    assert_eq!(
        session.revert(&action).unwrap_err(),
        EditError::MismatchedSnapshot
    );
}
