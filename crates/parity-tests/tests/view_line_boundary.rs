use std::cell::RefCell;

use codemirror_rs::view::{
    ScrollRect,
    bidi::Direction,
    cursor::{
        LineBoundaryBlock, LineBoundaryBlockKind, LineBoundaryGeometry, move_to_line_boundary,
    },
};
use codemirror_rs::{Assoc, EditorSelection, SelectionRange, Text};
use serde_json::{Value, json};

struct Host<'a> {
    spec: &'a Value,
    trace: RefCell<Vec<Value>>,
}

impl Host<'_> {
    fn record(&self, entry: Value) {
        self.trace.borrow_mut().push(entry);
    }
}

impl LineBoundaryGeometry for Host<'_> {
    fn line_block_at(&self, position: usize) -> Option<LineBoundaryBlock> {
        self.record(json!(["block", position]));
        (!self.spec["block"].is_null()).then(|| block(&self.spec["block"]))
    }

    fn line_wrapping(&self) -> bool {
        self.spec["wrap"].as_bool().unwrap()
    }

    fn coords_at(&self, position: usize) -> Option<ScrollRect> {
        self.record(json!(["coords", position, 1]));
        (!self.spec["coords"].is_null()).then(|| rect(&self.spec["coords"]))
    }

    fn editor_bounds(&self) -> ScrollRect {
        self.record(json!(["bounds"]));
        rect(&self.spec["bounds"])
    }

    fn text_direction_at(&self, position: usize) -> Direction {
        self.record(json!(["direction", position]));
        if self.spec["rtl"].as_bool().unwrap() {
            Direction::Rtl
        } else {
            Direction::Ltr
        }
    }

    fn hit_test(&self, x: f64, y: f64) -> Option<(usize, Assoc)> {
        self.record(json!(["hit", x, y, true]));
        let hit = &self.spec["hit"];
        (!hit.is_null()).then(|| (byte(&hit[0]), assoc(&hit[1]).unwrap()))
    }
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn assoc(value: &Value) -> Option<Assoc> {
    match value.as_i64().unwrap() {
        -1 => Some(Assoc::Before),
        0 => None,
        1 => Some(Assoc::After),
        _ => panic!("invalid association: {value}"),
    }
}

fn rect(value: &Value) -> ScrollRect {
    ScrollRect {
        left: value[0].as_f64().unwrap(),
        top: value[1].as_f64().unwrap(),
        right: value[2].as_f64().unwrap(),
        bottom: value[3].as_f64().unwrap(),
    }
}

fn block(value: &Value) -> LineBoundaryBlock {
    let kind = match &value[2] {
        Value::Array(children) => {
            LineBoundaryBlockKind::Composite(children.iter().map(block).collect())
        }
        Value::String(kind) if kind == "widget" => LineBoundaryBlockKind::Widget,
        Value::String(kind) if matches!(kind.as_str(), "text" | "breaks") => {
            LineBoundaryBlockKind::Text {
                widget_line_breaks: kind == "breaks",
            }
        }
        other => panic!("invalid block kind: {other}"),
    };
    LineBoundaryBlock {
        range: byte(&value[0])..byte(&value[1]),
        kind,
    }
}

fn selection(value: &Value) -> SelectionRange {
    EditorSelection::range(
        byte(&value[0]),
        byte(&value[1]),
        value[3].as_f64(),
        value[4].as_u64().map(|level| level.try_into().unwrap()),
        assoc(&value[2]),
    )
}

#[test]
fn move_and_geometry_queries_match_pinned_line_boundary() {
    for row in include_str!("fixtures/view_line_boundary.jsonl").lines() {
        let spec: Value = serde_json::from_str(row).unwrap();
        let host = Host {
            spec: &spec,
            trace: RefCell::default(),
        };
        let result = move_to_line_boundary(
            &Text::new(spec["source"].as_str().unwrap()),
            selection(&spec["start"]),
            spec["forward"].as_bool().unwrap(),
            spec["includeWrap"].as_bool().unwrap(),
            &host,
        )
        .unwrap_or_else(|| panic!("{}: no cursor", spec["name"]));
        let expected = selection(&spec["result"]);
        assert!(
            result.eq_with_assoc(&expected),
            "{}: {result:?} != {expected:?}",
            spec["name"]
        );
        assert_eq!(
            result.bidi_level(),
            expected.bidi_level(),
            "{}",
            spec["name"]
        );
        assert_eq!(
            result.goal_column(),
            expected.goal_column(),
            "{}",
            spec["name"]
        );
        assert_eq!(
            &host.trace.into_inner(),
            spec["trace"].as_array().unwrap(),
            "{}",
            spec["name"]
        );
    }
}

#[test]
fn rejects_invalid_native_geometry_and_positions() {
    let text = Text::new("éxyz");
    let run = |position, spec: Value| {
        let host = Host {
            spec: &spec,
            trace: RefCell::default(),
        };
        move_to_line_boundary(
            &text,
            EditorSelection::cursor(position, None, None, None),
            true,
            true,
            &host,
        )
    };
    assert!(run(1, json!({})).is_none());
    assert!(run(2, json!({})).is_none());
    assert!(run(2, json!({"block": [3, 5, "text"]})).is_none());
    assert!(run(2, json!({"block": [0, 6, "text"]})).is_none());
    assert!(
        run(
            2,
            json!({"block": [0, 5, "text"], "wrap": true, "coords": [0, 10, 0, 1]})
        )
        .is_none()
    );
    assert!(
        run(
            2,
            json!({"block": [0, 5, "text"], "wrap": true, "rtl": false,
        "coords": [2, 0, 2, 10], "bounds": [0, 0, 12, 20], "hit": [1, -1]})
        )
        .is_none()
    );
}
