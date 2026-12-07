use codemirror_state::{
    MapMode, RangeValue,
    utf16::numeric::{ChangeSet, Range, RangeSet, RangeSetBuilder},
};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Debug)]
struct Marker {
    id: isize,
    a: i32,
    b: i32,
    mode: MapMode,
    point: bool,
}
impl RangeValue for Marker {
    fn start_side(&self) -> i32 {
        self.a
    }
    fn end_side(&self) -> i32 {
        self.b
    }
    fn map_mode(&self) -> MapMode {
        self.mode
    }
    fn is_point(&self) -> bool {
        self.point
    }
}
#[derive(Default)]
struct Spans(Vec<String>);
fn ids(values: &[&Arc<Marker>]) -> String {
    values
        .iter()
        .map(|v| v.id.to_string())
        .collect::<Vec<_>>()
        .join(",")
}
impl codemirror_state::utf16::numeric::SpanIterator<Arc<Marker>> for Spans {
    fn span(&mut self, a: f64, b: f64, vs: &[&Arc<Marker>], k: usize) {
        self.0.push(format!("s:{a}:{b}:{}:{k}", ids(vs)));
    }
    fn point(&mut self, a: f64, b: f64, v: &Arc<Marker>, vs: &[&Arc<Marker>], k: usize, i: usize) {
        self.0
            .push(format!("p:{a}:{b}:{}:{}:{k}:{i}", v.id, ids(vs)));
    }
}
impl codemirror_state::RangeComparator<Arc<Marker>, f64> for Spans {
    fn compare_range(&mut self, a: f64, b: f64, old: &[&Arc<Marker>], new: &[&Arc<Marker>]) {
        self.0.push(format!("r:{a}:{b}:{}:{}", ids(old), ids(new)));
    }
    fn compare_point(
        &mut self,
        a: f64,
        b: f64,
        old: Option<&Arc<Marker>>,
        new: Option<&Arc<Marker>>,
    ) {
        let id = |v: Option<&Arc<Marker>>| v.map(|m| m.id.to_string()).unwrap_or_default();
        self.0.push(format!("p:{a}:{b}:{}:{}", id(old), id(new)));
    }
    fn bound_change(&mut self, at: f64) {
        self.0.push(format!("b:{at}"));
    }
}
fn row(r: Range<&Arc<Marker>>) -> Value {
    json!([r.value.id, r.from, r.to])
}

#[test]
fn fractional_markers_preserve_layer_order_sides_and_chunk_mapping() {
    for line in include_str!("fixtures/number_ranges.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let mut ranges = Vec::new();
        for (id, s) in case["spec"].as_array().unwrap().iter().enumerate() {
            let (from, to, a, b, m, point): (f64, f64, i32, i32, usize, bool) =
                serde_json::from_value(s.clone()).unwrap();
            let mode = [
                MapMode::Simple,
                MapMode::TrackDel,
                MapMode::TrackBefore,
                MapMode::TrackAfter,
            ][m];
            ranges.push(Range::new(
                from,
                to,
                Arc::new(Marker {
                    id: id as isize,
                    a,
                    b,
                    mode,
                    point,
                }),
            ));
        }
        let set = RangeSet::of(ranges.clone(), true).unwrap();
        let mut builder = RangeSetBuilder::new();
        ranges.sort_by(|a, b| a.from.total_cmp(&b.from).then(a.value.a.cmp(&b.value.a)));
        for r in ranges {
            builder.add(r.from, r.to, r.value).unwrap();
        }
        let changes = ChangeSet::from_json(&case["edits"].to_string()).unwrap();
        let mapped = set.map(changes.desc()).unwrap();
        let seeks: Vec<f64> = serde_json::from_value(case["seeks"].clone()).unwrap();
        let visits: Vec<[f64; 2]> = serde_json::from_value(case["visits"].clone()).unwrap();
        let mid = if set.len() > 100 { 249.375 } else { 1.375 };
        let added = Range::new(
            mid,
            mid + 0.5,
            Arc::new(Marker {
                id: -1,
                a: 0,
                b: 0,
                mode: MapMode::Simple,
                point: true,
            }),
        );
        let mut seen = Vec::new();
        let updated = set
            .update(
                vec![added.clone()],
                false,
                Some(&mut |r| {
                    seen.push(r.value.id);
                    r.value.id % 3 != 1
                }),
                Some([mid - 0.25, mid + 1.]),
            )
            .unwrap();
        assert_eq!(json!(seen), case["seen"]);
        let joined = RangeSet::join(&[&updated, &RangeSet::of(vec![added], false).unwrap()]);
        let comparisons: Vec<_> = visits
            .iter()
            .copied()
            .chain([[mid, mid + 1.]])
            .map(|[a, b]| {
                [
                    RangeSet::eq(&[&set], &[&updated], a, Some(b)).unwrap(),
                    RangeSet::eq(&[&updated], &[&set], a, Some(b)).unwrap(),
                    RangeSet::eq(&[&set, &updated], &[&set, &joined], a, None).unwrap(),
                ]
            })
            .collect();
        assert_eq!(json!(comparisons), case["equal"]);
        for (i, m) in [None, Some(0.), Some(0.375), Some(0.625)]
            .into_iter()
            .enumerate()
        {
            let updated_mapped = updated.map(changes.desc()).unwrap();
            let mut visitor = Spans::default();
            RangeSet::compare(&[&set], &[&mapped], changes.desc(), &mut visitor, m).unwrap();
            assert_eq!(json!(visitor.0), case["compared"][i][0]);
            visitor.0.clear();
            RangeSet::compare(
                &[&joined, &set],
                &[&updated_mapped, &joined],
                changes.desc(),
                &mut visitor,
                m,
            )
            .unwrap();
            assert_eq!(
                json!(visitor.0),
                case["compared"][i][1],
                "{} {i}",
                case["name"]
            );
            let mut spans = Spans::default();
            let open =
                RangeSet::spans(&[&updated, &set], mid - 0.5, mid + 1.25, &mut spans, m).unwrap();
            assert_eq!(json!([open, spans.0]), case["spans"][i], "{m:?}");
        }
        for (status, current) in [
            ("after", &mapped),
            ("updated", &updated),
            ("joined", &joined),
            ("initial", &set),
            ("initial", &builder.finish()),
        ] {
            let expected = &case[status];
            let mut cursor = current.iter(0.);
            let mut all = Vec::new();
            while cursor.current().is_some() {
                all.push(row(cursor.next().unwrap()));
            }
            let sought: Vec<_> = seeks
                .iter()
                .map(|&p| {
                    cursor.goto(p);
                    cursor.current().map(row)
                })
                .collect();
            let visited: Vec<_> = visits
                .iter()
                .map(|&[a, b]| {
                    let mut out = Vec::new();
                    current.between(a, b, |r| {
                        out.push(row(r));
                        out.len() != 6
                    });
                    out
                })
                .collect();
            // Compare numbers as f64, so JSON integers and decimals denote the same JS number.
            let compare = |got: &[Value], expected: &Value| {
                let num = |rows: &[Value]| {
                    rows.iter()
                        .map(|r| {
                            r.as_array()
                                .map(|a| a.iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>())
                        })
                        .collect::<Vec<_>>()
                };
                assert_eq!(
                    num(got),
                    num(expected.as_array().unwrap()),
                    "{} {status}",
                    case["name"]
                );
            };
            compare(&all, &expected["list"]);
            compare(
                &sought
                    .into_iter()
                    .map(|r| r.unwrap_or(Value::Null))
                    .collect::<Vec<_>>(),
                &expected["sought"],
            );
            for (got, reference) in visited.iter().zip(expected["visited"].as_array().unwrap()) {
                compare(got, reference);
            }
            assert_eq!(current.len() as u64, expected["size"].as_u64().unwrap());
            assert_eq!(current.end(), expected["end"].as_f64().unwrap());
        }
    }
}
