//! Replay mixed-ending chunk controls from SHA-512-verified @codemirror/merge 6.13.0.

use std::ops::Range;

use codemirror_merge::{Chunk, MergeView, MergeViewConfig, Side};
use codemirror_state::{Change, ChangeSet, EditorState, Transaction};
use serde_json::Value;

#[test]
fn shared_crlf_stays_outside_the_mixed_ending_revert() {
    for line in include_str!("fixtures/merge_mixed_revert.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let sides = [Side::A, Side::B];
        let read_docs = |field: &str| [0, 1].map(|i| row[field][i].as_str().unwrap());
        let [a, b] = read_docs("raw");
        let destination = if row["destination"] == "b-to-a" {
            Side::A
        } else {
            Side::B
        };
        let index = number(&row["index"]);
        let mut view = MergeView::new(
            EditorState::new(a),
            EditorState::new(b),
            MergeViewConfig {
                revert_to: Some(destination),
                ..MergeViewConfig::default()
            },
        )
        .unwrap();
        let check_initial = |view: &MergeView| {
            assert_eq!(docs(view), [a, b], "{name}: initial bytes");
            let viewports = [0, 1].map(|i| range(&row["viewports"][i]));
            let plan = view
                .plan_revert_controls(viewports, |at| {
                    let line = view.state(Side::A).text().line_at(at)?;
                    Some(line.number as f64 * 20.0)
                })
                .unwrap();
            let expected = [0, 1].map(|i| range(&row["ranges"][index][i]).start);
            assert_eq!(plan.len(), 1, "{name}: control at {expected:?}");
            assert_eq!(plan[0].control.chunk, index, "{name}");
            assert_eq!(plan[0].control.positions, expected, "{name}");
            assert_eq!(plan[0].top, row["top"].as_f64().unwrap(), "{name}");
            let ranges = chunk_ranges(view.chunks());
            let expected: Vec<_> = row["ranges"]
                .as_array()
                .unwrap()
                .iter()
                .map(|pair| [range(&pair[0]), range(&pair[1])])
                .collect();
            assert_eq!(ranges, expected, "{name}: chunk geometry");
        };
        check_initial(&view);

        let chunk = &view.chunks()[index];
        let target = view.state(destination).text();
        let source = view.state(destination.other()).text();
        let insert = source.slice(chunk.range(destination.other())).unwrap();
        let inverse = ChangeSet::single(Change::new(chunk.range(destination), insert))
            .unwrap()
            .inverted(target)
            .unwrap();
        let [a, b] = sides.map(|side| view.state(side).text());
        assert_eq!(
            chunk.apply(a, b, destination).unwrap().as_str(),
            read_docs("applied")[usize::from(destination == Side::B)],
            "{name}: standalone apply"
        );
        assert!(view.revert(index).unwrap());
        assert_eq!(docs(&view), read_docs("applied"), "{name}: revert bytes");

        view.dispatch(destination, Transaction::new(inverse))
            .unwrap();
        check_initial(&view);
        assert!(view.revert(index).unwrap());
        assert_eq!(docs(&view), read_docs("applied"), "{name}: replay bytes");
    }
}

fn docs(view: &MergeView) -> [&str; 2] {
    [Side::A, Side::B].map(|side| view.state(side).text().as_str())
}

fn chunk_ranges(chunks: &[Chunk]) -> Vec<[Range<usize>; 2]> {
    chunks
        .iter()
        .map(|chunk| [Side::A, Side::B].map(|side| chunk.range(side)))
        .collect()
}

fn range(value: &Value) -> Range<usize> {
    number(&value[0])..number(&value[1])
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}
