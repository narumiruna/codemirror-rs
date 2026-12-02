use codemirror_state::{
    EditError, MapMode, RangeComparator, RangeSetUpdate, RangeValue, SpanIterator,
    utf16::{ChangeSet, RangeSet, RangeSetBuilder, Text, UnitRange},
};
use serde_json::{Value, json};

#[derive(Clone, Debug)]
struct Marker {
    id: String,
    start: i32,
    end: i32,
    point: bool,
    mode: MapMode,
}

impl Marker {
    fn read(value: &Value) -> Self {
        Self {
            id: value[0].as_str().unwrap().into(),
            start: serde_json::from_value(value[1].clone()).unwrap(),
            end: serde_json::from_value(value[2].clone()).unwrap(),
            point: value[3].as_bool().unwrap(),
            mode: match value[4].as_u64().unwrap() {
                0 => MapMode::Simple,
                1 => MapMode::TrackDel,
                2 => MapMode::TrackBefore,
                3 => MapMode::TrackAfter,
                _ => unreachable!(),
            },
        }
    }
}

impl RangeValue for Marker {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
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
    fn map_mode(&self) -> MapMode {
        self.mode
    }
}

fn describe(range: &UnitRange<Marker>) -> Value {
    json!([range.from, range.to, range.value.id])
}

fn ids<'a>(markers: &[&'a Marker]) -> Vec<&'a str> {
    markers.iter().map(|marker| marker.id.as_str()).collect()
}

#[derive(Default)]
struct Trace(Vec<Value>);

impl SpanIterator<Marker> for Trace {
    fn span(&mut self, from: usize, to: usize, active: &[&Marker], open: usize) {
        self.0.push(json!(["span", from, to, ids(active), open]));
    }

    fn point(
        &mut self,
        from: usize,
        to: usize,
        value: &Marker,
        active: &[&Marker],
        open: usize,
        set: usize,
    ) {
        self.0
            .push(json!(["point", from, to, value.id, ids(active), open, set]));
    }
}

impl RangeComparator<Marker> for Trace {
    fn compare_range(&mut self, from: usize, to: usize, old: &[&Marker], new: &[&Marker]) {
        self.0.push(json!(["range", from, to, ids(old), ids(new)]));
    }

    fn compare_point(
        &mut self,
        from: usize,
        to: usize,
        old: Option<&Marker>,
        new: Option<&Marker>,
    ) {
        self.0.push(json!([
            "point",
            from,
            to,
            old.map(|m| &m.id),
            new.map(|m| &m.id)
        ]));
    }

    fn bound_change(&mut self, position: usize) {
        self.0.push(json!(["bound", position]));
    }
}

#[test]
fn unit_marker_positions_and_traversal_match_the_pinned_state() {
    for line in include_str!("fixtures/utf16_range_set.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let doc = Text::from_json(row["doc"].as_str().unwrap()).unwrap();
        let wire = row["wire"].as_str().unwrap();
        let changes = ChangeSet::from_json(wire).unwrap();
        assert_eq!(doc.len(), changes.length());
        let mut builder = RangeSetBuilder::new();
        for spec in row["descriptions"].as_array().unwrap() {
            builder
                .add(
                    serde_json::from_value(spec[0].clone()).unwrap(),
                    serde_json::from_value(spec[1].clone()).unwrap(),
                    Marker::read(&spec[2]),
                )
                .unwrap();
        }
        let initial = builder.finish();
        let mapped = initial.map(&changes).unwrap();
        assert_eq!(
            json!(mapped.iter(0).map(describe).collect::<Vec<_>>()),
            row["mapped"],
            "{wire}"
        );
        let mapped_desc = initial.map_desc(changes.desc()).unwrap();
        assert_eq!(
            json!(mapped_desc.iter(0).map(describe).collect::<Vec<_>>()),
            row["mapped"],
            "{wire}"
        );
        let updated = mapped
            .update(RangeSetUpdate {
                add: vec![Marker::read(&json!(["new-point", -1, -1, true, 1])).range(1, 1)],
                filter: Some(&mut |range| range.value.id != "last"),
                ..RangeSetUpdate::default()
            })
            .unwrap();
        assert_eq!(
            json!(updated.iter(0).map(describe).collect::<Vec<_>>()),
            row["updated"],
            "{wire}"
        );
        let sets = [&mapped, &updated];
        assert_eq!(
            json!(
                RangeSet::join(&sets)
                    .iter(2)
                    .map(describe)
                    .collect::<Vec<_>>()
            ),
            row["joined"],
            "{wire}"
        );
        assert_eq!(
            json!(
                RangeSet::iter_sets(&sets, 2)
                    .map(|(_, range)| describe(range))
                    .collect::<Vec<_>>()
            ),
            row["both"],
            "{wire}"
        );
        let mut trace = Trace::default();
        let open = RangeSet::spans(&[&updated], 1, changes.new_length(), &mut trace, None);
        assert_eq!(json!(trace.0), row["spanned"], "{wire}");
        assert_eq!(json!(open), row["open"], "{wire}");
        trace.0.clear();
        RangeSet::compare(&[&initial], &[&updated], changes.desc(), &mut trace, None);
        assert_eq!(json!(trace.0), row["compared"], "{wire}");
        trace.0.clear();
        updated.between(2, 5, |range| {
            trace.0.push(describe(range));
            true
        });
        assert_eq!(json!(trace.0), row["between"], "{wire}");
        assert_eq!(
            json!([
                RangeSet::eq(&[&mapped], &[&mapped], 0, None),
                RangeSet::eq(&[&mapped], &[&updated], 1, Some(6)),
            ]),
            row["equality"],
            "{wire}"
        );
        assert!(matches!(
            initial.map(&ChangeSet::of(6, []).unwrap()),
            Err(EditError::InvalidRange)
        ));
    }
}
