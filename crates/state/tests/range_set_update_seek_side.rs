//! Range set update cursor seeks from @codemirror/state 6.7.6.

use codemirror_state::{Range, RangeSet, RangeSetUpdate, RangeValue};
use serde_json::{Value, json};

#[derive(Clone)]
struct SidedRange {
    id: String,
    start: i32,
    end: i32,
    point: bool,
}

impl RangeValue for SidedRange {
    fn start_side(&self) -> i32 {
        self.start
    }

    fn end_side(&self) -> i32 {
        self.end
    }

    fn is_point(&self) -> bool {
        self.point
    }
}

fn ranges(value: &Value) -> Vec<Range<SidedRange>> {
    type Row = (String, usize, usize, i32, i32, bool);
    let rows: Vec<Row> = serde_json::from_value(value.clone()).unwrap();
    rows.into_iter()
        .map(|(id, from, to, start, end, point)| {
            SidedRange {
                id,
                start,
                end,
                point,
            }
            .range(from, to)
        })
        .collect()
}

fn check_cases(has_filter: bool) {
    for line in include_str!("fixtures/range_set_update_seek_side.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        if case["drop"].is_array() != has_filter {
            continue;
        }
        let dropped: Option<Vec<String>> = serde_json::from_value(case["drop"].clone()).unwrap();
        let bounds: Option<(usize, usize)> =
            serde_json::from_value(case["bounds"].clone()).unwrap();
        let mut visited = Vec::new();
        let mut filter = |range: &Range<SidedRange>| {
            visited.push(range.value.id.clone());
            !dropped.as_ref().unwrap().contains(&range.value.id)
        };
        let updated = RangeSet::of(ranges(&case["ranges"]), false)
            .unwrap()
            .update(RangeSetUpdate {
                add: ranges(&case["add"]),
                filter: has_filter
                    .then_some(&mut filter as &mut dyn FnMut(&Range<SidedRange>) -> bool),
                filter_range: bounds.map(|(from, to)| from..=to),
                ..Default::default()
            })
            .unwrap();
        let visible: Vec<_> = updated
            .iter(0)
            .map(|range| range.value.id.as_str())
            .collect();
        let id = case["id"].as_str().unwrap();
        assert_eq!(json!(visited), case["visited"], "{id}: filter calls");
        assert_eq!(json!(updated.len()), case["size"], "{id}: stored ranges");
        assert_eq!(json!(visible), case["visible"], "{id}: iteration");
    }
}

#[test]
fn adding_seeks_only_in_layers_that_are_rebuilt() {
    check_cases(false);
}

#[test]
fn filtering_starts_at_the_first_cursor_entry_in_each_layer() {
    check_cases(true);
}
