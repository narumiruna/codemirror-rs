//! Cursor movement uses reported lengths to skip a subtree but actual string
//! lengths within a leaf. A fractional skip is not an integer rope offset.

use super::{Text, max, min};
use crate::utf16::Direction;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Chunk {
    pub value: Vec<u16>,
    pub line_break: bool,
    pub done: bool,
}
impl Chunk {
    fn end() -> Self {
        Self {
            done: true,
            ..Default::default()
        }
    }
    fn separator() -> Self {
        Self {
            value: vec![10],
            line_break: true,
            done: false,
        }
    }
}

struct Frame {
    items: Items,
    offset: isize,
}
enum Items {
    Leaves(Vec<Vec<u16>>),
    Children(Vec<Text>),
}
impl Items {
    fn len(&self) -> usize {
        match self {
            Self::Leaves(l) => l.len(),
            Self::Children(c) => c.len(),
        }
    }
}
impl Frame {
    fn new(t: &Text, dir: isize) -> Self {
        let items = t
            .children()
            .map_or_else(|| Items::Leaves(t.to_lines()), Items::Children);
        let offset = if dir > 0 { 1 } else { 2 * items.len() as isize };
        Self { items, offset }
    }
}
fn slice_index(n: f64, len: usize) -> usize {
    let n = n.trunc();
    if n < 0. {
        len.saturating_sub((-n) as usize)
    } else {
        (n as usize).min(len)
    }
}

/// Call `advance(0.)` for the next chunk. A negative skip rewinds before
/// continuing in the cursor direction. An empty value can be distinct from EOF.
pub struct TextCursor {
    frames: Vec<Frame>,
    dir: isize,
}
impl TextCursor {
    fn step(&mut self, mut skip: f64, dir: isize) -> Chunk {
        loop {
            let depth = self.frames.len();
            let f = self.frames.last_mut().unwrap();
            let i = f.offset >> 1;
            if i == if dir > 0 { f.items.len() as isize } else { 0 } {
                if depth == 1 {
                    return Chunk::end();
                }
                self.frames.pop();
                if dir > 0 {
                    self.frames.last_mut().unwrap().offset += 1;
                }
            } else if f.offset & 1 == if dir > 0 { 0 } else { 1 } {
                f.offset += dir;
                if skip == 0. {
                    return Chunk::separator();
                }
                skip -= 1.;
            } else {
                let idx = (i + if dir < 0 { -1 } else { 0 }) as usize;
                match &f.items {
                    Items::Leaves(lines) => {
                        let s = &lines[idx];
                        f.offset += dir;
                        if s.len() as f64 > max(0., skip) {
                            let value = if dir > 0 {
                                &s[slice_index(skip, s.len())..]
                            } else {
                                &s[..slice_index(s.len() as f64 - skip, s.len())]
                            };
                            return Chunk {
                                value: value.into(),
                                line_break: false,
                                done: false,
                            };
                        }
                        skip -= s.len() as f64;
                    }
                    Items::Children(children) => {
                        let child = &children[idx];
                        if skip > child.length() {
                            skip -= child.length();
                            f.offset += dir;
                        } else {
                            if dir < 0 {
                                f.offset -= 1;
                            }
                            let frame = Frame::new(child, dir);
                            self.frames.push(frame);
                        }
                    }
                }
            }
        }
    }
    pub fn advance(&mut self, mut skip: f64) -> Chunk {
        if skip < 0. {
            skip = self.step(-skip, -self.dir).value.len() as f64;
        }
        self.step(skip, self.dir)
    }
}
/// A directional subrange, in Number coordinates and without range clipping.
pub struct RangeCursor {
    raw: TextCursor,
    pos: f64,
    from: f64,
    to: f64,
}
impl RangeCursor {
    pub fn advance(&mut self, mut skip: f64) -> Chunk {
        if skip < 0. {
            skip = max(skip, self.from - self.pos);
        } else if skip > 0. {
            skip = min(skip, self.to - self.pos);
        }
        let rev = self.raw.dir < 0;
        if if rev {
            self.pos <= self.from
        } else {
            self.pos >= self.to
        } {
            return Chunk::end();
        }
        skip += max(
            0.,
            if rev {
                self.pos - self.to
            } else {
                self.from - self.pos
            },
        );
        let mut limit = if rev {
            self.pos - self.from
        } else {
            self.to - self.pos
        };
        if skip > limit {
            skip = limit;
        }
        limit -= skip;
        let mut chunk = self.raw.advance(skip);
        let len = chunk.value.len();
        self.pos += (len as f64 + skip) * self.raw.dir as f64;
        if limit.is_nan() || len as f64 > limit {
            if rev {
                chunk.value.drain(..slice_index(len as f64 - limit, len));
            } else {
                chunk.value.truncate(slice_index(limit, len));
            }
        }
        chunk.done = chunk.value.is_empty();
        chunk.line_break &= !chunk.done;
        chunk
    }
}

enum Inner {
    All(TextCursor),
    Range(RangeCursor),
}
pub struct LineCursor {
    inner: Inner,
    after_break: bool,
    done: bool,
}
impl LineCursor {
    pub fn advance(&mut self, mut skip: f64) -> Chunk {
        loop {
            let c = match &mut self.inner {
                Inner::All(c) => c.advance(skip),
                Inner::Range(c) => c.advance(skip),
            };
            skip = 0.;
            if c.done && self.after_break {
                self.after_break = false;
            } else if c.done {
                self.done = true;
            } else if c.line_break {
                if !self.after_break {
                    self.after_break = true;
                    continue;
                }
            } else {
                self.after_break = false;
                return Chunk {
                    done: self.done,
                    ..c
                };
            }
            return Chunk {
                value: vec![],
                line_break: false,
                done: self.done,
            };
        }
    }
}
impl Text {
    pub fn iter(&self, dir: Direction) -> TextCursor {
        let dir = if dir == Direction::Forward { 1 } else { -1 };
        TextCursor {
            dir,
            frames: vec![Frame::new(self, dir)],
        }
    }
    pub fn iter_range(&self, from: f64, to: Option<f64>) -> RangeCursor {
        let to = to.unwrap_or(self.length());
        let rev = from > to;
        RangeCursor {
            raw: self.iter(if rev {
                Direction::Reverse
            } else {
                Direction::Forward
            }),
            pos: if rev { self.length() } else { 0. },
            from: min(from, to),
            to: max(from, to),
        }
    }
    pub fn iter_lines(
        &self,
        from: Option<f64>,
        to: Option<f64>,
    ) -> Result<LineCursor, super::LineQueryError> {
        let inner = if let Some(from) = from {
            let last = self.line_count() as f64 + 1.;
            let to = to.unwrap_or(last);
            let from = self.line(from)?.from;
            let end = if to == last {
                self.length()
            } else if to <= 1. {
                0.
            } else {
                self.line(to - 1.)?.to
            };
            Inner::Range(self.iter_range(from, Some(max(from, end))))
        } else {
            Inner::All(self.iter(Direction::Forward))
        };
        Ok(LineCursor {
            inner,
            after_break: true,
            done: false,
        })
    }
    fn shared_end(&self, other: &Self, rev: bool) -> f64 {
        let (Some(a), Some(b)) = (self.children(), other.children()) else {
            return 0.;
        };
        let mut length = 0.;
        for i in 0..a.len().min(b.len()) {
            let a = &a[if rev { a.len() - 1 - i } else { i }];
            let b = &b[if rev { b.len() - 1 - i } else { i }];
            if !a.same_node(b) {
                return length + a.shared_end(b, rev);
            }
            length += a.length() + 1.;
        }
        length
    }
    /// Compare chunks up to the reported end, skipping shared children.
    pub fn equals(&self, other: &Self) -> bool {
        if self.same_node(other) {
            return true;
        }
        if self.length() != other.length() || self.line_count() != other.line_count() {
            return false;
        }
        let mut pos = self.shared_end(other, false);
        let mut skip = pos;
        let end = self.length() - self.shared_end(other, true);
        let mut a = self.iter(Direction::Forward);
        let mut b = other.iter(Direction::Forward);
        loop {
            let chunk = a.advance(skip);
            if chunk != b.advance(skip) {
                return false;
            }
            pos += chunk.value.len() as f64;
            if chunk.done || pos >= end {
                return true;
            }
            skip = 0.;
        }
    }
}
