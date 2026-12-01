use std::{cell::Cell, ops::Range};

use codemirror_rs::{
    Assoc, EditorSelection, SelectionRange, Text,
    view::{
        ScrollRect,
        cursor::{VerticalGeometry, VerticalHit, VerticalLineBlock, move_vertically},
    },
};
use serde_json::Value;

fn position(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn side(value: &Value) -> Option<Assoc> {
    match value.as_i64().unwrap() {
        -1 => Some(Assoc::Before),
        0 => None,
        1 => Some(Assoc::After),
        _ => panic!("invalid side: {value}"),
    }
}

fn rect(value: &Value) -> ScrollRect {
    ScrollRect {
        left: number(&value[0]),
        top: number(&value[1]),
        right: number(&value[2]),
        bottom: number(&value[3]),
    }
}

fn selection(value: &Value) -> SelectionRange {
    let anchor = position(&value[0]);
    let head = position(&value[1]);
    if value[5].as_bool().unwrap() {
        EditorSelection::undirectional_range(anchor, head)
    } else {
        EditorSelection::range(
            anchor,
            head,
            value[3].as_f64(),
            value[4].as_u64().map(|level| level.try_into().unwrap()),
            side(&value[2]),
        )
    }
}

struct Trace<'a> {
    name: &'a str,
    calls: &'a [Value],
    used: Cell<usize>,
    atoms: &'a [Range<usize>],
}

impl Trace<'_> {
    fn next(&self, kind: &str) -> &Value {
        let index = self.used.get();
        let call = self.calls.get(index).unwrap_or_else(|| {
            panic!("{}: unexpected {kind} at query {index}", self.name);
        });
        assert_eq!(call[0], kind, "{}: query {index}", self.name);
        self.used.set(index + 1);
        call
    }
}

impl VerticalGeometry for Trace<'_> {
    fn content_bounds(&self) -> ScrollRect {
        rect(&self.next("bounds")[1])
    }

    fn text_height(&self) -> f64 {
        number(&self.next("height")[1])
    }

    fn default_character_width(&self) -> f64 {
        number(&self.next("width")[1])
    }

    fn coords_at(&self, pos: usize, assoc: Assoc) -> Option<ScrollRect> {
        let call = self.next("coords");
        assert_eq!(pos, position(&call[1]), "{}: caret offset", self.name);
        assert_eq!(Some(assoc), side(&call[2]), "{}: caret side", self.name);
        (!call[3].is_null()).then(|| rect(&call[3]))
    }

    fn line_block_at(&self, pos: usize) -> Option<VerticalLineBlock> {
        let call = self.next("block");
        assert_eq!(pos, position(&call[1]), "{}: line block", self.name);
        let block = &call[2];
        Some(VerticalLineBlock {
            from: position(&block[0]),
            top: number(&block[1]),
            bottom: number(&block[2]),
        })
    }

    fn hit_test(&self, x: f64, y: f64, scan: Assoc) -> Option<VerticalHit> {
        let call = self.next("hit");
        assert_eq!(x, number(&call[1]), "{}: hit x", self.name);
        assert_eq!(y, number(&call[2]), "{}: hit y", self.name);
        assert_eq!(call[3], false, "upstream requests an imprecise hit");
        assert_eq!(Some(scan), side(&call[4]), "{}: hit direction", self.name);
        Some(VerticalHit {
            position: position(&call[5][0]),
            assoc: side(&call[5][1]).unwrap(),
        })
    }

    fn atomic_ranges(&self) -> &[Range<usize>] {
        self.atoms
    }
}

#[test]
fn moves_match_pinned_vertical_cursor_and_query_traces() {
    let mut scenarios = 0;
    let mut moves = 0;
    for line in include_str!("fixtures/view_vertical_cursor.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let text = Text::new(row["source"].as_str().unwrap());
        let atoms: Vec<_> = row["atoms"]
            .as_array()
            .unwrap()
            .iter()
            .map(|range| position(&range[0])..position(&range[1]))
            .collect();
        let mut previous = None;
        scenarios += 1;
        for step in row["steps"].as_array().unwrap() {
            let start = if step["start"].is_null() {
                previous.unwrap()
            } else {
                selection(&step["start"])
            };
            let trace = Trace {
                name,
                calls: step["trace"].as_array().unwrap(),
                used: Cell::new(0),
                atoms: &atoms,
            };
            let forward = step["forward"].as_bool().unwrap();
            let result = move_vertically(&text, start, forward, step["distance"].as_f64(), &trace)
                .unwrap_or_else(|| panic!("{name}: expected a cursor"));
            assert_eq!(trace.used.get(), trace.calls.len(), "{name}: query count");
            let expected = selection(&step["cursor"]);
            assert_eq!(result, expected, "{name}: range and goal");
            assert_eq!(result.assoc(), expected.assoc(), "{name}: association");
            assert_eq!(
                result.bidi_level(),
                expected.bidi_level(),
                "{name}: bidi level"
            );
            assert_eq!(
                result.undirectional(),
                expected.undirectional(),
                "{name}: direction flag"
            );
            previous = Some(result);
            moves += 1;
        }
    }
    assert_eq!((scenarios, moves), (17, 26));
}

struct NativeGeometry {
    bounds: ScrollRect,
    caret: Option<ScrollRect>,
    height: f64,
    hit: Option<usize>,
    atoms: Vec<Range<usize>>,
    hit_count: Cell<usize>,
}

impl VerticalGeometry for NativeGeometry {
    fn content_bounds(&self) -> ScrollRect {
        self.bounds
    }

    fn text_height(&self) -> f64 {
        self.height
    }

    fn default_character_width(&self) -> f64 {
        1.0
    }

    fn coords_at(&self, _: usize, _: Assoc) -> Option<ScrollRect> {
        self.caret
    }

    fn line_block_at(&self, _: usize) -> Option<VerticalLineBlock> {
        None
    }

    fn hit_test(&self, _: f64, _: f64, _: Assoc) -> Option<VerticalHit> {
        self.hit_count.set(self.hit_count.get() + 1);
        self.hit.map(|position| VerticalHit {
            position,
            assoc: Assoc::Before,
        })
    }

    fn atomic_ranges(&self) -> &[Range<usize>] {
        &self.atoms
    }
}

#[test]
fn native_projection_rejects_invalid_or_nonadvancing_geometry() {
    let doc = Text::new("😀\nlast");
    let cursor = SelectionRange::new(0, 0);
    let mut geometry = NativeGeometry {
        bounds: ScrollRect {
            top: 0.0,
            bottom: 20.0,
            left: 0.0,
            right: 10.0,
        },
        caret: Some(ScrollRect {
            top: 0.0,
            bottom: 1.0,
            left: 2.0,
            right: 2.0,
        }),
        height: 1.5,
        hit: Some(0),
        atoms: Vec::new(),
        hit_count: Cell::new(0),
    };
    for distance in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(move_vertically(&doc, cursor, true, Some(distance), &geometry).is_none());
    }
    assert!(move_vertically(&doc, SelectionRange::new(1, 1), true, None, &geometry).is_none());
    assert_eq!(geometry.hit_count.get(), 0);

    // The height rounds down to a zero scan step. A same-row hit must not loop.
    assert!(move_vertically(&doc, cursor, true, Some(2.0), &geometry).is_none());
    assert_eq!(geometry.hit_count.get(), 1);

    geometry.height = 12.0;
    // The host can report no approximate hit or an invalid UTF-8 boundary.
    for hit in [None, Some(2), Some(doc.len() + 1)] {
        geometry.hit = hit;
        assert!(move_vertically(&doc, cursor, true, None, &geometry).is_none());
    }

    geometry.hit = Some(doc.len());
    assert!(move_vertically(&doc, cursor, true, Some(100.0), &geometry).is_some());
    geometry.atoms.push(1..doc.len());
    assert!(move_vertically(&doc, cursor, true, Some(100.0), &geometry).is_none());
    geometry.atoms.clear();
    geometry.caret = None;
    assert!(move_vertically(&doc, cursor, true, None, &geometry).is_none());
    geometry.bounds.top = f64::NAN;
    assert!(move_vertically(&doc, cursor, true, None, &geometry).is_none());
}
