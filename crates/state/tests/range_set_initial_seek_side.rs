//! Initial cursor seeks as observed with @codemirror/state 6.7.6.

use codemirror_state::{RangeSet, RangeValue, SpanIterator};
use serde_json::{Value, json};

struct Point {
    id: String,
    start: i32,
    end: i32,
}

impl RangeValue for Point {
    fn start_side(&self) -> i32 {
        self.start
    }

    fn end_side(&self) -> i32 {
        self.end
    }

    fn is_point(&self) -> bool {
        true
    }
}

type PointRow = (String, usize, usize, i32, i32);

fn cases() -> impl Iterator<Item = (Value, [RangeSet<Point>; 2], usize)> {
    include_str!("fixtures/range_set_initial_seek_side.jsonl")
        .lines()
        .map(|line| {
            let case: Value = serde_json::from_str(line).unwrap();
            let rows: [Vec<PointRow>; 2] = serde_json::from_value(case["sets"].clone()).unwrap();
            let sets = rows.map(|rows| {
                let ranges = rows
                    .into_iter()
                    .map(|(id, from, to, start, end)| Point { id, start, end }.range(from, to))
                    .collect();
                RangeSet::of(ranges, false).unwrap()
            });
            let from = serde_json::from_value(case["from"].clone()).unwrap();
            (case, sets, from)
        })
}

#[test]
fn iterators_seek_by_end_position_and_side() {
    for (case, sets, from) in cases() {
        let single = sets.each_ref().map(|set| {
            set.iter(from)
                .map(|range| range.value.id.as_str())
                .collect::<Vec<_>>()
        });
        assert_eq!(json!(single), case["single"], "single sets, from {from}");
        let combined: Vec<_> = RangeSet::iter_sets(&sets.each_ref(), from)
            .map(|(_, range)| range.value.id.as_str())
            .collect();
        assert_eq!(json!(combined), case["combined"], "combined, from {from}");
    }
}

#[derive(Default)]
struct Points(Vec<Value>);

impl SpanIterator<Point> for Points {
    fn span(&mut self, _from: usize, _to: usize, _active: &[&Point], _open_start: usize) {}

    fn point(
        &mut self,
        from: usize,
        to: usize,
        point: &Point,
        _active: &[&Point],
        open_start: usize,
        index: usize,
    ) {
        self.0.push(json!([from, to, point.id, open_start, index]));
    }
}

#[test]
fn span_queries_seek_by_end_position_and_side() {
    for (case, sets, from) in cases() {
        let to = serde_json::from_value(case["to"].clone()).unwrap();
        let mut points = Points::default();
        let open = RangeSet::spans(&sets.each_ref(), from, to, &mut points, None);
        assert_eq!(json!(points.0), case["points"], "points, from {from}");
        assert_eq!(json!(open), case["open"], "open count, from {from}");
    }
}
