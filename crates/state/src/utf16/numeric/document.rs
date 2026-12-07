//! A Text's reported length and its line strings are separate in State 6.7.6.
//! Keep both, including per-child lengths: flattening first changes later queries.

use super::{Error, LineQueryError, index, max, min, parse};
use crate::{EditError, utf16 as unit};
use std::sync::Arc;

mod cursor;
mod pack;
pub use cursor::{Chunk, LineCursor, RangeCursor, TextCursor};

#[derive(Clone, Debug)]
pub struct Text(Arc<Node>);
#[derive(Debug)]
struct Node {
    length: f64,
    lines: usize,
    body: Body,
}
#[derive(Debug)]
enum Body {
    Native(unit::Text),
    Leaf(Vec<Vec<u16>>),
    Branch(Vec<Text>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub number: usize,
    pub from: f64,
    pub to: f64,
    pub text: Vec<u16>,
}

impl From<unit::Text> for Text {
    fn from(text: unit::Text) -> Self {
        Self::node(text.len() as f64, text.line_count(), Body::Native(text))
    }
}
impl Default for Text {
    fn default() -> Self {
        unit::Text::default().into()
    }
}
impl Text {
    fn node(length: f64, lines: usize, body: Body) -> Self {
        Self(Arc::new(Node {
            length,
            lines,
            body,
        }))
    }
    fn leaf(lines: Vec<Vec<u16>>, length: f64) -> Self {
        Self::node(length, lines.len(), Body::Leaf(lines))
    }
    fn branch(children: Vec<Self>, length: f64) -> Self {
        Self::node(
            length,
            children.iter().map(Self::line_count).sum(),
            Body::Branch(children),
        )
    }
    pub fn length(&self) -> f64 {
        self.0.length
    }
    pub fn line_count(&self) -> usize {
        self.0.lines
    }
    pub fn children(&self) -> Option<Vec<Self>> {
        match &self.0.body {
            Body::Native(t) => t
                .children()
                .map(|c| c.iter().cloned().map(Self::from).collect()),
            Body::Branch(c) => Some(c.clone()),
            Body::Leaf(_) => None,
        }
    }
    fn is_leaf(&self) -> bool {
        match &self.0.body {
            Body::Native(t) => t.children().is_none(),
            Body::Leaf(_) => true,
            Body::Branch(_) => false,
        }
    }
    pub fn same_node(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || matches!((&self.0.body,&other.0.body),(Body::Native(a),Body::Native(b)) if a.same_node(b))
    }
    pub fn to_lines(&self) -> Vec<Vec<u16>> {
        match &self.0.body {
            Body::Native(t) => t.to_lines(),
            Body::Leaf(l) => l.clone(),
            Body::Branch(c) => c.iter().flat_map(Self::to_lines).collect(),
        }
    }
    /// Encode stored lines, not `slice_string(0, None, ...)`. The line array
    /// does not encode the reported length or the tree layout.
    pub fn to_json(&self) -> String {
        let mut out = String::from("[");
        for (i, l) in self.to_lines().into_iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            unit::write_json_string(&mut out, l).unwrap();
        }
        out.push(']');
        out
    }
    pub fn from_json(s: &str) -> Result<Self, Error> {
        Ok(unit::Text::from_json(parse(s)?.get())?.into())
    }
    /// Build checked UTF-16 text only if every node has consistent geometry.
    /// Preserve the logical children and the stored (not reparsed) breaks.
    pub fn to_checked(&self) -> Result<unit::Text, EditError> {
        let expected = index(self.length())?;
        let doc = match &self.0.body {
            Body::Native(t) => t.clone(),
            Body::Leaf(l) => {
                unit::Text::from_lines(&l.iter().map(Vec::as_slice).collect::<Vec<_>>())?
            }
            Body::Branch(c) => unit::Text::from_children(
                c.iter().map(Self::to_checked).collect::<Result<_, _>>()?,
            )?,
        };
        (doc.len() == expected)
            .then_some(doc)
            .ok_or(EditError::InvalidRange)
    }
    pub fn line(&self, n: f64) -> Result<Line, LineQueryError> {
        if n < 1. || n > self.line_count() as f64 {
            return Err(LineQueryError::RangeError);
        }
        self.line_inner(n, true, 1, 0.)
    }
    pub fn line_at(&self, pos: f64) -> Result<Line, LineQueryError> {
        if pos < 0. || pos > self.length() {
            return Err(LineQueryError::RangeError);
        }
        self.line_inner(pos, false, 1, 0.)
    }
    fn line_inner(
        &self,
        n: f64,
        by_line: bool,
        mut number: usize,
        mut from: f64,
    ) -> Result<Line, LineQueryError> {
        if let Some(children) = self.children() {
            for child in children {
                let end = from + child.length();
                let lines = child.line_count();
                if if by_line {
                    (number + lines) as f64 - 1. >= n
                } else {
                    end >= n
                } {
                    return child.line_inner(n, by_line, number, from);
                }
                number += lines;
                from = end + 1.;
            }
        } else {
            for text in self.to_lines() {
                let to = from + text.len() as f64;
                if if by_line { number as f64 >= n } else { to >= n } {
                    return Ok(Line {
                        number,
                        from,
                        to,
                        text,
                    });
                }
                number += 1;
                from = to + 1.;
            }
        }
        Err(LineQueryError::TypeError)
    }
    fn clip(&self, from: f64, to: Option<f64>) -> (f64, f64) {
        let a = max(0., min(self.length(), from));
        (a, max(a, min(self.length(), to.unwrap_or(self.length()))))
    }
    pub fn slice_string(&self, from: f64, to: Option<f64>, separator: &[u16]) -> Vec<u16> {
        let (from, to) = self.clip(from, to);
        let mut out = Vec::new();
        let mut pos = 0.;
        if let Some(children) = self.children() {
            for (i, child) in children.iter().enumerate() {
                if !within(pos, to) {
                    break;
                }
                let end = pos + child.length();
                if i > 0 && pos > from {
                    out.extend(separator);
                }
                if from < end && to > pos {
                    out.extend(child.slice_string(from - pos, Some(to - pos), separator));
                }
                pos = end + 1.;
            }
        } else {
            for (i, line) in self.to_lines().into_iter().enumerate() {
                if !within(pos, to) {
                    break;
                }
                let end = pos + line.len() as f64;
                if i > 0 && pos > from {
                    out.extend(separator);
                }
                if from < end && to > pos {
                    let a = (from - pos) as usize;
                    let b = ((to - pos) as usize).min(line.len());
                    out.extend(&line[a..b]);
                }
                pos = end + 1.;
            }
        }
        out
    }
    pub fn slice(&self, from: f64, to: Option<f64>) -> Self {
        let (from, to) = self.clip(from, to);
        let mut parts = Vec::new();
        self.decompose(from, to, &mut parts, false, false)
            .expect("no open edges");
        Self::pack(parts, to - from)
    }
    pub fn append(&self, other: &Self) -> Result<Self, LineQueryError> {
        self.replace(self.length(), self.length(), other)
    }
    pub fn replace(&self, from: f64, to: f64, other: &Self) -> Result<Self, LineQueryError> {
        let (from, to) = self.clip(from, Some(to));
        if self.is_leaf() && other.is_leaf() {
            let source = self.to_lines();
            let mut lines = slice_lines(&source, 0., from);
            append_lines(&other.to_lines(), &mut lines, 0., 1e9);
            append_lines(&source, &mut lines, to, 1e9);
            let length = self.length() + other.length() - (to - from);
            return Ok(if lines.len() <= 32 {
                Self::leaf(lines, length)
            } else {
                Self::pack(
                    lines
                        .chunks(32)
                        .map(|l| Self::leaf(l.to_vec(), line_length(l)))
                        .collect(),
                    length,
                )
            });
        }
        if other.line_count() < self.line_count()
            && let Some(mut children) = self.children()
        {
            let mut pos = 0.;
            for (i, child) in children.iter().enumerate() {
                let end = pos + child.length();
                if from >= pos && to <= end {
                    let updated = child.replace(from - pos, to - pos, other)?;
                    let lines = self.line_count() - child.line_count() + updated.line_count();
                    if updated.line_count() < lines / 16 && updated.line_count() > lines / 64 {
                        children[i] = updated;
                        return Ok(Self::branch(
                            children,
                            self.length() - (to - from) + other.length(),
                        ));
                    }
                    return self.splice(pos, end, &updated);
                }
                pos = end + 1.;
            }
        }
        self.splice(from, to, other)
    }
    fn splice(&self, from: f64, to: f64, other: &Self) -> Result<Self, LineQueryError> {
        let mut parts = Vec::new();
        self.decompose(0., from, &mut parts, false, true)?;
        if other.length() != 0. && !other.length().is_nan() {
            other.decompose(0., other.length(), &mut parts, true, true)?;
        }
        self.decompose(to, self.length(), &mut parts, true, false)?;
        Ok(Self::pack(
            parts,
            self.length() - (to - from) + other.length(),
        ))
    }
    fn decompose(
        &self,
        from: f64,
        to: f64,
        parts: &mut Vec<Self>,
        left: bool,
        right: bool,
    ) -> Result<(), LineQueryError> {
        if let Some(children) = self.children() {
            let mut pos = 0.;
            for c in children {
                if !within(pos, to) {
                    break;
                }
                let end = pos + c.length();
                if from <= end && to >= pos {
                    let left = left && pos <= from;
                    let right = right && end >= to;
                    if pos >= from && end <= to && !left && !right {
                        parts.push(c);
                    } else {
                        c.decompose(from - pos, to - pos, parts, left, right)?;
                    }
                }
                pos = end + 1.;
            }
        } else {
            let part = if from <= 0. && to >= self.length() {
                self.clone()
            } else {
                Self::leaf(
                    slice_lines(&self.to_lines(), from, to),
                    min(to, self.length()) - max(0., from),
                )
            };
            if left {
                let prev = parts
                    .pop()
                    .filter(Self::is_leaf)
                    .ok_or(LineQueryError::TypeError)?;
                let mut joined = prev.to_lines();
                append_lines(&part.to_lines(), &mut joined, 0., part.length());
                if joined.len() <= 32 {
                    parts.push(Self::leaf(joined, prev.length() + part.length()));
                } else {
                    let tail = joined.split_off(joined.len() / 2);
                    for lines in [joined, tail] {
                        let len = line_length(&lines);
                        parts.push(Self::leaf(lines, len));
                    }
                }
            } else {
                parts.push(part);
            }
        }
        Ok(())
    }
}
// NaN is not inside the interval (nor is it greater than the end).
fn within(position: f64, end: f64) -> bool {
    position <= end
}
fn line_length(lines: &[Vec<u16>]) -> f64 {
    lines.iter().fold(-1., |n, l| n + (l.len() as f64 + 1.))
}
fn slice_lines(lines: &[Vec<u16>], from: f64, to: f64) -> Vec<Vec<u16>> {
    let mut out = vec![vec![]];
    append_lines(lines, &mut out, from, to);
    out
}
fn append_lines(lines: &[Vec<u16>], out: &mut Vec<Vec<u16>>, from: f64, to: f64) {
    let mut pos = 0.;
    let mut first = true;
    for line in lines {
        if !within(pos, to) {
            break;
        }
        let end = pos + line.len() as f64;
        if end >= from {
            let b = if end > to {
                (to - pos) as usize
            } else {
                line.len()
            };
            let a = ((from - pos) as usize).min(b);
            if first {
                if let Some(last) = out.last_mut() {
                    last.extend(&line[a..b]);
                }
                first = false;
            } else {
                out.push(line[a..b].into());
            }
        }
        pos = end + 1.;
    }
}
