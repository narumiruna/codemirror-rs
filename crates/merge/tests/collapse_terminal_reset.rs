//! Replay terminal collapse ranges from pinned @codemirror/merge 6.13.0.

use std::{ops::Range, sync::Arc};

use codemirror_merge::{
    CollapseConfig, MergeView, MergeViewConfig, ProjectionRow, Side, get_chunks,
};
use codemirror_state::{Change, ChangeSet, EditorState, Transaction};
use serde_json::Value;

#[test]
fn resetting_collapse_uses_the_last_line_even_at_unterminated_eof() {
    for line in include_str!("fixtures/merge_collapse_terminal_reset.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let a = row["a"].as_str().unwrap();
        let b = row["b"].as_str().unwrap();
        let collapse = Some(CollapseConfig {
            margin: byte(&row["collapse"]["margin"]),
            min_size: byte(&row["collapse"]["minSize"]),
        });
        let installed = row["installed"].as_bool().unwrap();
        let mut view = MergeView::new(
            EditorState::new(a),
            EditorState::new(b),
            MergeViewConfig {
                collapse_unchanged: if installed { collapse } else { None },
                ..MergeViewConfig::default()
            },
        )
        .unwrap();
        let check = |view: &MergeView, phase: &str, editor: &str| {
            for (i, (side, doc)) in [(Side::A, a), (Side::B, editor)].into_iter().enumerate() {
                let expected: Vec<_> = row[phase][i]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(range)
                    .collect();
                assert_eq!(
                    view.state(side).text().as_str(),
                    doc,
                    "{name}: {phase} {side:?} bytes"
                );
                let projection = view.projection();
                assert_eq!(
                    projection.collapsed_ranges(side),
                    expected,
                    "{name}: {phase} {side:?} ranges"
                );
                let rows: Vec<_> = projection
                    .rows(side)
                    .iter()
                    .filter_map(|row| match row {
                        ProjectionRow::Collapsed { range, .. } => Some(range.clone()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(rows, expected, "{name}: {phase} {side:?} rows");
            }
        };
        check(&view, "before", b);
        let chunks = get_chunks(view.state(Side::A)).unwrap().unwrap().0;
        if installed {
            view.reconfigure_collapse(collapse);
        } else {
            view.reconfigure(MergeViewConfig {
                collapse_unchanged: collapse,
                ..view.config()
            });
        }
        for side in [Side::A, Side::B] {
            let (current, current_side) = get_chunks(view.state(side)).unwrap().unwrap();
            assert_eq!(current_side, side, "{name}");
            assert!(
                Arc::ptr_eq(&current, &chunks),
                "{name}: reset must keep chunks"
            );
        }
        check(&view, "reset", b);

        let edit = &row["edit"];
        let changes =
            ChangeSet::single(Change::new(range(edit), edit[2].as_str().unwrap())).unwrap();
        view.dispatch(Side::B, Transaction::new(changes)).unwrap();
        check(&view, "after", row["editor"].as_str().unwrap());
    }
}

fn range(value: &Value) -> Range<usize> {
    byte(&value[0])..byte(&value[1])
}

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}
