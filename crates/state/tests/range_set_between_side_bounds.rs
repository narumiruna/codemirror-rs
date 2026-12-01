//! Range query endpoint sides from @codemirror/state 6.7.6.

use codemirror_state::{RangeSet, RangeValue};
use serde_json::{Value, json};

struct SidedRange {
    id: String,
    start: i32,
    end: i32,
}

impl RangeValue for SidedRange {
    fn start_side(&self) -> i32 {
        self.start
    }

    fn end_side(&self) -> i32 {
        self.end
    }
}

#[test]
fn between_uses_the_pinned_side_bounds_at_query_endpoints() {
    for line in include_str!("fixtures/range_set_between_side_bounds.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let (from, to): (usize, usize) = serde_json::from_value(case["query"].clone()).unwrap();
        let inputs: Vec<(String, usize, usize, i32, i32)> =
            serde_json::from_value(case["ranges"].clone()).unwrap();
        let ranges = inputs
            .into_iter()
            .map(|(id, from, to, start, end)| SidedRange { id, start, end }.range(from, to))
            .collect();
        let set = RangeSet::of(ranges, true).unwrap();
        for (name, keep_going) in [("visited", true), ("first", false)] {
            let mut visited = Vec::new();
            set.between(from, to, |range| {
                visited.push(json!([range.value.id, range.from, range.to]));
                keep_going
            });
            assert_eq!(json!(visited), case[name], "{}: {name}", case["id"]);
        }
    }
}
