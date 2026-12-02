use std::{
    cell::{Cell, RefCell},
    iter,
    num::NonZeroUsize,
};

use codemirror_rs::{
    Assoc, EditorState, Extension, LINE_SEPARATOR, TAB_SIZE, Text,
    view::{
        Viewport,
        cursor::{
            HitTestBlock, HitTestBlockKind, HitTestGeometry, HitTestMetrics, VerticalHit,
            pos_at_coords,
        },
    },
};
use serde_json::{Value, json};

fn side(assoc: Assoc) -> i8 {
    match assoc {
        Assoc::Before => -1,
        Assoc::After => 1,
    }
}

struct Host<'a> {
    spec: &'a Value,
    active_block: Cell<usize>,
    trace: RefCell<Vec<Value>>,
}

impl<'a> Host<'a> {
    fn new(spec: &'a Value) -> Self {
        Self {
            spec,
            active_block: Cell::default(),
            trace: RefCell::default(),
        }
    }

    fn active(&self) -> &Value {
        &self.spec["blocks"][self.active_block.get()]
    }

    fn record(&self, query: Value) {
        self.trace.borrow_mut().push(query);
    }
}

impl HitTestGeometry for Host<'_> {
    fn metrics(&self) -> HitTestMetrics {
        let metrics = &self.spec["metrics"];
        HitTestMetrics {
            content_left: number(&metrics[0]),
            document_top: number(&metrics[1]),
            document_height: number(&metrics[2]),
            text_height: number(&metrics[3]),
            default_line_height: number(&metrics[4]),
            default_character_width: number(&metrics[5]),
            wrap_column: metrics[6].as_f64(),
        }
    }

    fn block_at_height(&self, offset: f64) -> Option<HitTestBlock> {
        self.record(json!(["block", offset]));
        let (index, block) = self.spec["blocks"]
            .as_array()?
            .iter()
            .enumerate()
            .find(|(_, row)| (number(&row[2])..=number(&row[3])).contains(&offset))?;
        self.active_block.set(index);
        Some(HitTestBlock {
            range: byte(&block[0])..byte(&block[1]),
            top: number(&block[2]),
            bottom: number(&block[3]),
            kind: if block[4].is_null() {
                HitTestBlockKind::Widget
            } else {
                HitTestBlockKind::Text
            },
        })
    }

    fn text_edge(&self, position: usize, assoc: Assoc) -> Option<f64> {
        self.record(json!(["edge", position, side(assoc)]));
        let edge = usize::from(assoc == Assoc::Before);
        self.active()[4][edge]
            .as_f64()
            .map(|y| y + self.metrics().document_top)
    }

    fn hit_test_inline(&self, block: &HitTestBlock, [x, y]: [f64; 2]) -> Option<VerticalHit> {
        self.record(json!(["inline", block.range.start, x, y]));
        let hit = &self.active()[5];
        (!hit.is_null()).then(|| VerticalHit {
            position: byte(&hit[0]),
            assoc: assoc(&hit[1]).unwrap(),
        })
    }
}

fn assoc(value: &Value) -> Option<Assoc> {
    match value.as_i64() {
        Some(-1) => Some(Assoc::Before),
        Some(1) => Some(Assoc::After),
        None => None,
        _ => panic!("invalid association: {value}"),
    }
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

#[test]
fn hit_positions_and_geometry_queries_match_pinned_lookup() {
    for row in include_str!("fixtures/view_block_hit_test.jsonl").lines() {
        let spec: Value = serde_json::from_str(row).unwrap();
        let text = match spec["stored"].as_array() {
            Some(lines) => {
                let lines: Vec<_> = lines.iter().map(|line| line.as_str().unwrap()).collect();
                Text::from_lines(&lines)
            }
            None => Text::new(spec["source"].as_str().unwrap()),
        };
        let separator = spec["separator"]
            .as_str()
            .map(|separator| LINE_SEPARATOR.of(separator.into()));
        let tab_size = spec["tabSize"]
            .as_u64()
            .map(|size| TAB_SIZE.of(NonZeroUsize::new(size.try_into().unwrap()).unwrap()));
        let extension = Extension::group(separator.into_iter().chain(tab_size));
        let state = EditorState::create_from_text(text, None, extension).unwrap();
        let bounds = &spec["viewport"];
        let interval = byte(&bounds[0])..byte(&bounds[1]);
        let viewport = Viewport::new(state.text(), interval.clone(), iter::once(interval)).unwrap();
        for step in spec["steps"].as_array().unwrap() {
            let host = Host::new(&spec);
            let point = [number(&step["point"][0]), number(&step["point"][1])];
            let hit = pos_at_coords(
                &state,
                &viewport,
                point,
                step["precise"].as_bool().unwrap(),
                assoc(&step["scan"]),
                &host,
            );
            let result = hit.map_or(Value::Null, |hit| json!([hit.position, side(hit.assoc)]));
            let label = format!("{}: {}", spec["name"], step["label"]);
            assert_eq!(result, step["result"], "{label}");
            // JSON numeric values distinguish integers from equal floating point values.
            let trace = host.trace.into_inner();
            let expected = step["trace"].as_array().unwrap();
            assert_eq!(trace.len(), expected.len(), "{label}: {trace:?}");
            for (query, expected) in trace.iter().zip(expected) {
                let query = query.as_array().unwrap();
                let expected = expected.as_array().unwrap();
                assert_eq!(query.len(), expected.len(), "{label}");
                assert_eq!(query[0], expected[0], "{label}");
                for (actual, expected) in query[1..].iter().zip(&expected[1..]) {
                    assert_eq!(number(actual), number(expected), "{label}: {query:?}");
                }
            }
        }
    }
}

#[test]
fn rejects_invalid_native_inputs_and_scans_that_cannot_advance() {
    let state = EditorState::new("😀\r\nx");
    let viewport = Viewport::complete(state.text());
    let mut spec = json!({"metrics": [10, 40, 20, 0, 16, 2]});
    for block in [
        json!([1, 7, 0, 20, null]),            // scalar split
        json!([5, 7, 0, 20, null]),            // CRLF split
        json!([0, 8, 0, 20, null]),            // past document end
        json!([0, 7, 0, 20, [1, 18], [1, 1]]), // invalid inline hit
    ] {
        spec["blocks"] = json!([block]);
        let host = Host::new(&spec);
        assert_eq!(
            pos_at_coords(&state, &viewport, [13.0, 50.0], false, None, &host),
            None
        );
    }
    spec["blocks"] = json!([[0, 7, 0, 20, null]]);
    let host = Host::new(&spec);
    assert_eq!(
        pos_at_coords(
            &state,
            &viewport,
            [13.0, 60.0],
            false,
            Some(Assoc::After),
            &host
        ),
        None
    );
    assert_eq!(
        pos_at_coords(&state, &viewport, [f64::NAN, 50.0], false, None, &host),
        None
    );
}
