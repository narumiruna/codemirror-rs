//! Point traversal after an atomic range, as observed with @codemirror/state 6.7.6.

use codemirror_state::{ChangeSet, RangeComparator, RangeSet, RangeValue, SpanIterator};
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

fn cases() -> impl Iterator<Item = (Value, [RangeSet<Point>; 2], usize)> {
    include_str!("fixtures/range_set_crossed_point_edges.jsonl")
        .lines()
        .map(|line| {
            let case: Value = serde_json::from_str(line).unwrap();
            let length = usize::try_from(case["length"].as_u64().unwrap()).unwrap();
            let atom = Point {
                id: "atom".into(),
                start: 0,
                end: 0,
            }
            .range(0, 2);
            let points = case["endSides"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(i, end)| {
                    Point {
                        id: format!("p{i}"),
                        start: 1,
                        end: i32::try_from(end.as_i64().unwrap()).unwrap(),
                    }
                    .range(2, 2)
                })
                .collect();
            let sets = [
                RangeSet::of(vec![atom], false).unwrap(),
                RangeSet::of(points, false).unwrap(),
            ];
            (case, sets, length)
        })
}

fn ids<'a>(points: &[&'a Point]) -> Vec<&'a str> {
    points.iter().map(|point| point.id.as_str()).collect()
}

#[derive(Default)]
struct Recorder(Vec<Value>);

impl SpanIterator<Point> for Recorder {
    fn span(&mut self, from: usize, to: usize, active: &[&Point], open: usize) {
        self.0.push(json!(["span", from, to, ids(active), open]));
    }

    fn point(
        &mut self,
        from: usize,
        to: usize,
        point: &Point,
        active: &[&Point],
        open: usize,
        rank: usize,
    ) {
        self.0.push(json!([
            "point",
            from,
            to,
            point.id,
            ids(active),
            open,
            rank
        ]));
    }
}

impl RangeComparator<Point> for Recorder {
    fn compare_range(&mut self, from: usize, to: usize, old: &[&Point], new: &[&Point]) {
        self.0.push(json!(["range", from, to, ids(old), ids(new)]));
    }

    fn compare_point(&mut self, from: usize, to: usize, old: Option<&Point>, new: Option<&Point>) {
        self.0.push(json!([
            "point",
            from,
            to,
            old.map(|point| &point.id),
            new.map(|point| &point.id)
        ]));
    }

    fn bound_change(&mut self, pos: usize) {
        self.0.push(json!(["bound", pos]));
    }
}

#[test]
fn spans_match_the_pin_at_crossed_point_edges() {
    for (case, sets, length) in cases() {
        let mut recorder = Recorder::default();
        let open = RangeSet::spans(&sets.each_ref(), 0, length, &mut recorder, None);
        assert_eq!(json!(recorder.0), case["spans"], "{}", case["id"]);
        assert_eq!(json!(open), case["open"], "{}", case["id"]);
    }
}

#[test]
fn compare_matches_the_pin_at_crossed_point_edges() {
    for (case, sets, length) in cases() {
        let mut recorder = Recorder::default();
        let changes = ChangeSet::default().desc(length).unwrap();
        RangeSet::compare(&sets.each_ref(), &[], &changes, &mut recorder, None);
        assert_eq!(json!(recorder.0), case["diff"], "{}", case["id"]);
    }
}
