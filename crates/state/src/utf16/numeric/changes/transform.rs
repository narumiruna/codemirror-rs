//! Section transforms from State 6.7.6. Section extents and the stored text
//! are independent: slice inserted content at a Number offset, not a unit index.

use super::{ChangeDesc, ChangeSet, Text};
use crate::utf16::numeric::LineQueryError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransformError {
    MismatchedLength,
    /// Section walkers require finite, nonnegative extents (or the gap marker
    /// -1). Reject malformed geometry rather than looping without progress.
    InvalidGeometry,
    Text(LineQueryError),
}
impl From<LineQueryError> for TransformError {
    fn from(e: LineQueryError) -> Self {
        Self::Text(e)
    }
}

type Result<T> = std::result::Result<T, TransformError>;
#[derive(Clone, Copy)]
struct Input<'a> {
    desc: &'a ChangeDesc,
    text: Option<&'a [Option<Text>]>,
}
impl<'a> From<&'a ChangeDesc> for Input<'a> {
    fn from(desc: &'a ChangeDesc) -> Self {
        Self { desc, text: None }
    }
}
impl<'a> From<&'a ChangeSet> for Input<'a> {
    fn from(set: &'a ChangeSet) -> Self {
        Self {
            desc: set.desc(),
            text: Some(&set.inserts),
        }
    }
}
struct Cursor<'a> {
    input: Input<'a>,
    i: usize,
    len: f64,
    ins: f64,
    off: f64,
}
impl<'a> Cursor<'a> {
    fn new(input: Input<'a>) -> Result<Self> {
        if input
            .desc
            .0
            .iter()
            .any(|&[l, i]| !l.is_finite() || l < 0. || !i.is_finite() || i < 0. && i != -1.)
        {
            return Err(TransformError::InvalidGeometry);
        }
        let mut c = Self {
            input,
            i: 0,
            len: 0.,
            ins: 0.,
            off: 0.,
        };
        c.load();
        Ok(c)
    }
    fn load(&mut self) {
        [self.len, self.ins] = self.input.desc.0.get(self.i).copied().unwrap_or([0., -2.]);
        self.off = 0.;
    }
    fn next(&mut self) {
        if !self.done() {
            self.i += 1;
        }
        self.load();
    }
    fn done(&self) -> bool {
        self.i == self.input.desc.0.len()
    }
    fn forward(&mut self, n: f64) {
        if n == self.len {
            self.next();
        } else {
            self.len -= n;
            self.off += n;
        }
    }
    fn forward_new(&mut self, n: f64) {
        if self.ins == -1. {
            self.forward(n);
        } else if self.ins == n {
            self.next();
        } else {
            self.ins -= n;
            self.off += n;
        }
    }
    fn text(&self) -> Text {
        self.input
            .text
            .and_then(|t| t.get(self.i)?.clone())
            .unwrap_or_default()
    }
}
struct Output(ChangeSet);
impl Output {
    fn new() -> Self {
        Self(ChangeSet::new(vec![]))
    }
    fn section(&mut self, len: f64, ins: f64, open: bool) {
        if len == 0. && ins <= 0. {
            return;
        }
        if let Some(last) = self.0.desc.0.last_mut() {
            if ins <= 0. && ins == last[1] {
                last[0] += len;
                return;
            }
            if len == 0. && last[0] == 0. {
                last[1] += ins;
                return;
            }
            if open {
                last[0] += len;
                last[1] += ins;
                return;
            }
        }
        self.0.desc.0.push([len, ins]);
        self.0.inserts.push(None);
    }
    fn insert(&mut self, t: Text) -> Result<()> {
        if t.length() == 0. {
            return Ok(());
        }
        let last = self
            .0
            .inserts
            .last_mut()
            .ok_or(TransformError::InvalidGeometry)?;
        *last = Some(if let Some(old) = last {
            old.append(&t)?
        } else {
            t
        });
        Ok(())
    }
    fn finish(mut self) -> ChangeSet {
        for (&[_, ins], text) in self.0.desc.0.iter().zip(&mut self.0.inserts) {
            if ins == 0. && text.is_none() {
                *text = Some(Text::default());
            }
        }
        self.0
    }
}
impl ChangeSet {
    /// Split sections at protected Number-coordinate ranges. A zero-width insertion
    /// at a range edge is outside the protection, including at touching edges.
    pub fn filter_protected(&self, ranges: &[std::ops::Range<f64>]) -> Result<(Self, ChangeDesc)> {
        let mut end = 0.;
        let length = self.desc.length();
        for r in ranges {
            if !(r.start >= end && r.end >= r.start && r.end <= length) {
                return Err(TransformError::InvalidGeometry);
            }
            end = r.end;
        }
        let mut c = Cursor::new(self.into())?;
        let mut allowed = Output::new();
        let mut denied = Output::new();
        let mut pos = 0.;
        for (stop, block) in ranges
            .iter()
            .flat_map(|r| [(r.start, false), (r.end, true)])
            .chain([(f64::INFINITY, false)])
        {
            while !c.done() && (pos < stop || !block && pos == stop && c.len == 0.) {
                let len = c.len.min(stop - pos);
                let ins = if c.ins < 0. || c.off == 0. { c.ins } else { 0. };
                allowed.section(len, if block { -1. } else { ins }, false);
                denied.section(len, if block { ins } else { -1. }, false);
                if !block && ins > 0. {
                    allowed.insert(c.text())?;
                }
                c.forward(len);
                pos += len;
            }
        }
        Ok((allowed.finish(), denied.finish().desc))
    }
}
fn compose(a: Input<'_>, b: Input<'_>) -> Result<ChangeSet> {
    let full = a.text.is_some();
    let (mut a, mut b) = (Cursor::new(a)?, Cursor::new(b)?);
    let mut out = Output::new();
    let mut open = false;
    loop {
        if a.done() && b.done() {
            return Ok(out.finish());
        } else if a.ins == 0. {
            out.section(a.len, 0., open);
            a.next();
        } else if b.len == 0. && !b.done() {
            out.section(0., b.ins, open);
            if full {
                out.insert(b.text())?;
            }
            b.next();
        } else if a.done() || b.done() {
            return Err(TransformError::MismatchedLength);
        } else {
            let piece = if a.ins < 0. { a.len } else { a.ins }.min(b.len);
            let count = out.0.desc.0.len();
            if a.ins == -1. {
                let ins = if b.ins == -1. {
                    -1.
                } else if b.off != 0. {
                    0.
                } else {
                    b.ins
                };
                out.section(piece, ins, open);
                if full && ins != 0. {
                    out.insert(b.text())?;
                }
            } else if b.ins == -1. {
                out.section(if a.off != 0. { 0. } else { a.len }, piece, open);
                if full {
                    out.insert(a.text().slice(a.off, Some(a.off + piece)))?;
                }
            } else {
                out.section(
                    if a.off != 0. { 0. } else { a.len },
                    if b.off != 0. { 0. } else { b.ins },
                    open,
                );
                if full && b.off == 0. {
                    out.insert(b.text())?;
                }
            }
            open = (a.ins > piece || b.ins >= 0. && b.len > piece)
                && (open || out.0.desc.0.len() > count);
            a.forward_new(piece);
            b.forward(piece);
        }
    }
}
fn rebase(a: Input<'_>, b: Input<'_>, before: bool) -> Result<ChangeSet> {
    let full = a.text.is_some();
    let (mut a, mut b) = (Cursor::new(a)?, Cursor::new(b)?);
    let mut out = Output::new();
    let mut inserted = None;
    loop {
        if a.done() && b.len != 0. || b.done() && a.len != 0. {
            return Err(TransformError::MismatchedLength);
        }
        if a.ins == -1. && b.ins == -1. {
            let piece = a.len.min(b.len);
            out.section(piece, -1., false);
            a.forward(piece);
            b.forward(piece);
        } else if b.ins >= 0.
            && (a.ins < 0.
                || inserted == Some(a.i)
                || a.off == 0. && (b.len < a.len || b.len == a.len && !before))
        {
            let mut left = b.len;
            out.section(b.ins, -1., false);
            while left != 0. {
                if a.done() {
                    return Err(TransformError::MismatchedLength);
                }
                let piece = a.len.min(left);
                if a.ins >= 0. && inserted != Some(a.i) && a.len <= piece {
                    out.section(0., a.ins, false);
                    if full {
                        out.insert(a.text())?;
                    }
                    inserted = Some(a.i);
                }
                a.forward(piece);
                left -= piece;
            }
            b.next();
        } else if a.ins >= 0. {
            let mut len = 0.;
            let mut left = a.len;
            while left != 0. {
                if b.ins == -1. {
                    let piece = left.min(b.len);
                    len += piece;
                    left -= piece;
                    b.forward(piece);
                } else if b.ins == 0. && b.len < left {
                    left -= b.len;
                    b.next();
                } else {
                    break;
                }
            }
            let fresh = inserted != Some(a.i);
            out.section(len, if fresh { a.ins } else { 0. }, false);
            if full && fresh {
                out.insert(a.text())?;
            }
            inserted = Some(a.i);
            a.forward(a.len - left);
        } else if a.done() && b.done() {
            return Ok(out.finish());
        } else {
            return Err(TransformError::MismatchedLength);
        }
    }
}
impl ChangeDesc {
    pub fn compose(&self, after: &Self) -> Result<Self> {
        if self.is_empty() {
            Ok(after.clone())
        } else if after.is_empty() {
            Ok(self.clone())
        } else {
            Ok(compose(self.into(), after.into())?.desc)
        }
    }
    pub fn map(&self, over: &Self, before: bool) -> Result<Self> {
        if over.is_empty() {
            Ok(self.clone())
        } else {
            Ok(rebase(self.into(), over.into(), before)?.desc)
        }
    }
}
impl ChangeSet {
    pub fn compose(&self, after: &Self) -> Result<Self> {
        if self.desc.is_empty() {
            Ok(after.clone())
        } else if after.desc.is_empty() {
            Ok(self.clone())
        } else {
            compose(self.into(), after.into())
        }
    }
    /// Rebase onto another set. An empty concurrent set preserves all sections.
    pub fn map(&self, over: &Self, before: bool) -> Result<Self> {
        if over.desc.is_empty() {
            Ok(self.clone())
        } else {
            self.map_desc(&over.desc, before)
        }
    }
    /// Rebase with a description. Unlike `map`, this always walks the sections.
    pub fn map_desc(&self, over: &ChangeDesc, before: bool) -> Result<Self> {
        rebase(self.into(), over.into(), before)
    }
}
