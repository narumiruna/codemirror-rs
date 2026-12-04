use codemirror_merge::{DiffConfig, MergePaneGeometry, MergeSpacer, Side, Utf16MergeSession};
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, Text, TransactionChanges, TransactionSpec,
};
use serde_json::Value;

const SIDES: [Side; 2] = [Side::A, Side::B];

fn position(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(text: Text) -> EditorState {
    EditorState::new(text, EditorSelection::single(0, 0)).unwrap()
}

fn spaces(rows: &Value) -> Vec<MergeSpacer> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|row| MergeSpacer {
            position: position(&row[0]),
            height: row[1].as_f64().unwrap(),
            after: row[2].as_bool().unwrap(),
        })
        .collect()
}

fn check_spaces(actual: &[MergeSpacer], expected: &[MergeSpacer], name: &str) {
    assert_eq!(actual.len(), expected.len(), "{name}: {actual:?}");
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(actual.position, expected.position, "{name}");
        assert_eq!(actual.after, expected.after, "{name}");
        assert!(
            (actual.height - expected.height).abs() < 1e-12,
            "{name}: {actual:?} != {expected:?}"
        );
    }
}

#[test]
fn replays_pinned_spacer_updates_and_mapping_in_exact_units() {
    let mut lines = include_str!("fixtures/merge_alignment_utf16.jsonl").lines();
    let pin: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    assert_eq!(pin["package"], "@codemirror/merge@6.13.0");
    for line in lines {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let [a, b] = [0, 1].map(|i| state(text(&row["lines"][i])));
        let rounds = row["measurements"].as_array().unwrap();
        let mut installed = [0, 1].map(|i| spaces(&rounds[0]["old"][i]));
        let mut merge = Utf16MergeSession::new(a, b, DiffConfig::default());
        for measure in rounds {
            let panes = [0, 1].map(|i| {
                check_spaces(&installed[i], &spaces(&measure["old"][i]), name);
                MergePaneGeometry {
                    document_top: measure["tops"][i].as_f64().unwrap(),
                    content_height: measure["heights"][i].as_f64().unwrap(),
                    viewport_start: position(&measure["viewports"][i]),
                    spacers: &installed[i],
                }
            });
            let mut queries = measure["queries"].as_array().unwrap().iter();
            let plan = merge
                .plan_alignment(panes, |side, at| {
                    let expected = queries
                        .next()
                        .unwrap_or_else(|| panic!("{name}: extra query {side:?} at {at}"));
                    assert_eq!(side, SIDES[position(&expected[0])], "{name}");
                    assert_eq!(at, position(&expected[1]), "{name}");
                    expected[2].as_f64()
                })
                .unwrap_or_else(|| panic!("{name}: invalid plan"));
            assert_eq!(queries.len(), 0, "{name}: missing queries");
            for (i, plan) in plan.into_iter().enumerate() {
                let expected = &measure["updates"][i];
                if let Some(plan) = plan {
                    check_spaces(&plan, &spaces(expected), name);
                    installed[i] = plan;
                } else {
                    assert!(expected.is_null(), "{name}: missing update");
                }
            }
        }
        for step in row["steps"].as_array().unwrap() {
            let i = position(&step["side"]);
            let edits = step["changes"].as_array().unwrap().iter().map(|edit| {
                let units: Vec<u16> = serde_json::from_value(edit[2].clone()).unwrap();
                let insert = merge.state(SIDES[i]).to_text(&units).unwrap();
                Change::new(position(&edit[0])..position(&edit[1]), insert)
            });
            let changes = ChangeSet::of(merge.state(SIDES[i]).text().len(), edits).unwrap();
            let accepted = merge
                .dispatch(
                    SIDES[i],
                    &[TransactionSpec {
                        changes: Some(TransactionChanges::Prepared(&changes)),
                        ..TransactionSpec::default()
                    }],
                )
                .unwrap();
            installed[i] = installed[i]
                .iter()
                .filter_map(|spacer| spacer.map_utf16(accepted.changes().desc()))
                .collect();
            check_spaces(&installed[i], &spaces(&step["spacers"]), name);
            assert_eq!(
                *merge.state(SIDES[i]).text(),
                text(&step["lines"]),
                "{name}"
            );
        }
    }
}

#[test]
fn rejects_invalid_lossless_geometry_before_querying_the_host() {
    let draft = state(Text::from_lines(&[&[0xd800, 0xdc00]]).unwrap());
    let merge = Utf16MergeSession::new(draft.clone(), draft, DiffConfig::default());
    let pane = MergePaneGeometry {
        document_top: 0.0,
        content_height: 20.0,
        viewport_start: 1,
        spacers: &[],
    };
    let outside = MergeSpacer {
        position: 3,
        height: 1.0,
        after: true,
    };
    let negative = MergeSpacer {
        position: 1,
        height: -1.0,
        after: true,
    };
    for bad in [
        MergePaneGeometry {
            viewport_start: 3,
            ..pane
        },
        MergePaneGeometry {
            spacers: &[outside],
            ..pane
        },
        MergePaneGeometry {
            spacers: &[negative],
            ..pane
        },
        MergePaneGeometry {
            content_height: f64::NAN,
            ..pane
        },
    ] {
        assert!(
            merge
                .plan_alignment([pane, bad], |_, _| panic!("invalid geometry was measured"))
                .is_none()
        );
    }
    assert!(
        merge
            .plan_alignment([pane, pane], |_, _| Some(f64::INFINITY))
            .is_none()
    );
}
