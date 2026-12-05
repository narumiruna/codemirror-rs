use std::cell::RefCell;

use codemirror_state::{
    RangeComparator, RangeSetUpdate, RangeValue, SpanIterator,
    utf16::{ChangeSet, RangeSet, RangeSetBuilder},
};
use serde_json::{Value, json};

#[derive(Clone)]
struct Marker<'a> {
    name: &'static str,
    kind: &'static str,
    start: i32,
    end: i32,
    point: bool,
    compare: &'a RefCell<Vec<Value>>,
}

impl RangeValue for Marker<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.compare
            .borrow_mut()
            .push(json!(["eq", self.name, other.name]));
        self.kind == other.kind
    }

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

fn names(markers: &[&Marker<'_>]) -> Vec<&'static str> {
    markers.iter().map(|m| m.name).collect()
}

#[derive(Default)]
struct Spans(Vec<Value>);

impl SpanIterator<Marker<'_>> for Spans {
    fn span(&mut self, from: usize, to: usize, active: &[&Marker<'_>], open_start: usize) {
        self.0
            .push(json!(["span", from, to, names(active), open_start]));
    }

    fn point(
        &mut self,
        from: usize,
        to: usize,
        value: &Marker<'_>,
        active: &[&Marker<'_>],
        open_start: usize,
        rank: usize,
    ) {
        self.0.push(json!([
            "point",
            from,
            to,
            value.name,
            names(active),
            open_start,
            rank
        ]));
    }
}

struct Diff<'a>(&'a RefCell<Vec<Value>>);

impl RangeComparator<Marker<'_>> for Diff<'_> {
    fn compare_range(&mut self, from: usize, to: usize, old: &[&Marker<'_>], new: &[&Marker<'_>]) {
        self.0
            .borrow_mut()
            .push(json!(["range", from, to, names(old), names(new)]));
    }

    fn compare_point(
        &mut self,
        from: usize,
        to: usize,
        old: Option<&Marker<'_>>,
        new: Option<&Marker<'_>>,
    ) {
        self.0.borrow_mut().push(json!([
            "point",
            from,
            to,
            old.map(|m| m.name),
            new.map(|m| m.name)
        ]));
    }

    fn bound_change(&mut self, pos: usize) {
        self.0.borrow_mut().push(json!(["bound", pos]));
    }
}

fn check_cases(with_point: bool) {
    let length = "😀x".encode_utf16().count();
    let changes = ChangeSet::of(length, []).unwrap();
    for line in include_str!("fixtures/range_set_compare_value_counts.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        if case["point"] != with_point {
            continue;
        }
        let compare = RefCell::new(Vec::new());
        let marker = |name, kind, start, end, point| Marker {
            name,
            kind,
            start,
            end,
            point,
            compare: &compare,
        };
        let mut builder = RangeSetBuilder::new();
        builder
            .add(0, 2, marker("original", "mark", 0, 1, false))
            .unwrap();
        if with_point {
            // This point starts between the two units of the surrogate pair.
            builder
                .add(1, 2, marker("point", "point", -1, 0, true))
                .unwrap();
        }
        let old = builder.finish();
        let mut add = vec![marker("replacement", "mark", 0, 1, false).range(0, 2)];
        if case["extra"] == true {
            add.push(marker("extra", "extra", 0, 0, false).range(0, 3));
        }
        let updated = old
            .update(RangeSetUpdate {
                add,
                filter: Some(&mut |range| range.value.name != "original"),
                ..Default::default()
            })
            .unwrap();
        let min = case["min"].as_i64().and_then(|n| usize::try_from(n).ok());
        let mut spans = Spans::default();
        let open = RangeSet::spans(&[&updated], 0, length, &mut spans, min);
        assert_eq!(json!(spans.0), case["spans"], "{line}");
        assert_eq!(json!(open), case["open"], "{line}");

        RangeSet::compare(
            &[&old],
            &[&updated],
            changes.desc(),
            &mut Diff(&compare),
            min,
        );
        assert_eq!(json!(*compare.borrow()), case["compare"], "{line}");
    }
}

#[test]
fn compares_regular_span_value_counts_before_values() {
    check_cases(false);
}

#[test]
fn compares_point_cover_value_counts_before_values() {
    check_cases(true);
}
