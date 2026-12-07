use std::{
    cell::RefCell,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdout, Command, Stdio},
};

use codemirror_rs::utf16::view::selection_layers::{LayerRect, SelectionGeometry};
use codemirror_rs::{
    Assoc,
    utf16::{
        EditorState, SelectionRange,
        commands::{MeasuredVerticalLayout, VerticalGeometry, measured_vertical_step},
    },
    view::ScrollRect,
};
use serde_json::{Value, json};
use std::ops::Range;

impl SelectionGeometry for Host {
    fn caret_rect(&mut self, pos: usize, side: Assoc) -> Option<LayerRect> {
        let [left, top, h] = self.bounds(pos, side);
        Some(LayerRect {
            left,
            top,
            right: left,
            bottom: top + h,
        })
    }
    fn selection_rects(&mut self, range: Range<usize>) -> Vec<LayerRect> {
        let rects: Vec<[f64; 4]> = serde_json::from_value(
            self.call(json!({"op":"selection","from":range.start,"to":range.end})),
        )
        .unwrap();
        rects
            .into_iter()
            .map(|[left, top, right, bottom]| LayerRect {
                left,
                top,
                right,
                bottom,
            })
            .collect()
    }
}

pub(super) struct Host {
    child: Child,
    out: BufReader<ChildStdout>,
    pub hits: Vec<Value>,
}
impl Host {
    pub(super) fn open() -> Self {
        let mut child = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Sta",
                "-File",
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../commands/tests/fixtures/projected_motion/wpf.ps1"
                ),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            out,
            hits: Vec::new(),
        }
    }
    pub(super) fn call(&mut self, q: Value) -> Value {
        writeln!(self.child.stdin.as_mut().unwrap(), "{q}").unwrap();
        let mut s = String::new();
        assert_ne!(self.out.read_line(&mut s).unwrap(), 0, "host closed on {q}");
        serde_json::from_str(&s).unwrap()
    }
    pub(super) fn bounds(&mut self, head: usize, side: Assoc) -> [f64; 3] {
        serde_json::from_value(self.call(json!({"op":"box","pos":head,"side":side_value(side)})))
            .unwrap()
    }
    pub(super) fn hit(&mut self, x: f64, y: f64) -> (usize, Assoc) {
        let (pos, side): (usize, i8) =
            serde_json::from_value(self.call(json!({"op":"hit","x":x,"y":y}))).unwrap();
        self.hits.push(json!([x, y, pos, side]));
        (
            pos,
            match side {
                1 => Assoc::After,
                -1 => Assoc::Before,
                _ => panic!("invalid hit affinity"),
            },
        )
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.child.stdin.take();
        let _ = self.child.wait();
    }
}
pub(super) fn side_value(side: Assoc) -> i8 {
    if side == Assoc::After { 1 } else { -1 }
}

pub(super) struct Rows<'a> {
    pub host: &'a RefCell<Host>,
    pub state: &'a EditorState,
    pub content: ScrollRect,
    pub text_height: f64,
    pub rtl: bool,
}
impl Rows<'_> {
    pub fn edge(&self, probe: usize, direction: Assoc) -> (usize, Assoc) {
        let mut host = self.host.borrow_mut();
        let [_, y, h] = host.bounds(probe, Assoc::After);
        host.hit(
            if (direction == Assoc::After) != self.rtl {
                self.content.right - 1.
            } else {
                self.content.left + 1.
            },
            y + h / 2.,
        )
    }
}
impl MeasuredVerticalLayout for Rows<'_> {
    fn frame(&self) -> (ScrollRect, f64) {
        (self.content, self.text_height)
    }
    fn caret(&mut self, pos: usize, side: Assoc) -> Option<ScrollRect> {
        let [left, top, h] = self.host.borrow_mut().bounds(pos, side);
        Some(ScrollRect {
            left,
            right: left,
            top,
            bottom: top + h,
        })
    }
    fn hit(&mut self, x: f64, y: f64, _: Assoc) -> Option<(usize, Assoc)> {
        Some(self.host.borrow_mut().hit(x, y))
    }
}
impl VerticalGeometry for Rows<'_> {
    fn move_vertically(
        &mut self,
        start: SelectionRange,
        dir: Assoc,
        distance: Option<f64>,
    ) -> Option<SelectionRange> {
        measured_vertical_step(self.state, start, dir, distance, self)
    }
}
