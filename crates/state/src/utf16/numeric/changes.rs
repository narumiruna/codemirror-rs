use super::{Error, Text, index, number, parse};
use crate::{
    EditError, MapMode, SerializationError,
    js_number::json,
    utf16::{self as unit, wire},
};
use std::ops::Range;

mod transform;
pub use transform::TransformError;

const DESC: SerializationError = SerializationError::InvalidFormat("numeric change description");
const SET: SerializationError = SerializationError::InvalidFormat("numeric change set");

/// Raw Number section pairs. A negative second length denotes a gap. The
/// decoder preserves even noncanonical sections rather than coalescing them.
#[derive(Clone, Debug)]
pub struct ChangeDesc(Vec<[f64; 2]>);
impl ChangeDesc {
    pub fn from_sections(sections: Vec<[f64; 2]>) -> Self {
        Self(sections)
    }
    pub fn sections(&self) -> &[[f64; 2]] {
        &self.0
    }
    pub fn length(&self) -> f64 {
        self.0.iter().fold(0., |l, s| l + s[0])
    }
    pub fn new_length(&self) -> f64 {
        self.0
            .iter()
            .fold(0., |l, &[n, i]| l + if i < 0. { n } else { i })
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty() || matches!(self.0.as_slice(),[[_,i]] if *i<0.)
    }
    /// `None` means deleted context, not an out-of-range position. As in the
    /// pin, the upper-bound check runs only if no section returns a position.
    pub fn map_pos(&self, pos: f64, assoc: f64, mode: MapMode) -> Result<Option<f64>, EditError> {
        Self::map_sections(self.0.iter().copied(), pos, assoc, mode)
    }
    fn map_sections(
        sections: impl Iterator<Item = [f64; 2]>,
        pos: f64,
        assoc: f64,
        mode: MapMode,
    ) -> Result<Option<f64>, EditError> {
        let (mut a, mut b) = (0., 0.);
        for [len, ins] in sections {
            let end = a + len;
            if ins < 0. {
                if end > pos {
                    return Ok(Some(b + (pos - a)));
                }
                b += len;
            } else {
                if end >= pos
                    && match mode {
                        MapMode::Simple => false,
                        MapMode::TrackDel => a < pos && end > pos,
                        MapMode::TrackBefore => a < pos,
                        MapMode::TrackAfter => end > pos,
                    }
                {
                    return Ok(None);
                }
                if end > pos || end == pos && assoc < 0. && (len == 0. || len.is_nan()) {
                    return Ok(Some(if pos == a || assoc < 0. { b } else { b + ins }));
                }
                b += ins;
            }
            a = end;
        }
        if pos > a {
            Err(EditError::InvalidRange)
        } else {
            Ok(Some(b))
        }
    }
    pub fn to_json(&self) -> String {
        format!(
            "[{}]",
            self.0
                .iter()
                .flatten()
                .map(|n| json(*n))
                .collect::<Vec<_>>()
                .join(",")
        )
    }
    pub fn from_json(s: &str) -> Result<Self, Error> {
        let a = wire::array(parse(s)?, DESC)?;
        let (pairs, []) = a.as_chunks::<2>() else {
            return Err(Error::RangeError);
        };
        Ok(Self(
            pairs
                .iter()
                .map(|[a, b]| Ok([number(a, DESC)?, number(b, DESC)?]))
                .collect::<Result<_, SerializationError>>()?,
        ))
    }
    pub fn inverted(&self) -> Self {
        Self(
            self.0
                .iter()
                .map(|&[n, i]| if i < 0. { [n, i] } else { [i, n] })
                .collect(),
        )
    }
    pub fn gaps(&self) -> impl Iterator<Item = (f64, f64, f64)> + '_ {
        let (mut a, mut b) = (0., 0.);
        self.0.iter().filter_map(move |&[len, ins]| {
            let gap = (ins < 0.).then_some((a, b, len));
            a += len;
            b += if ins < 0. { len } else { ins };
            gap
        })
    }
    fn groups(
        &self,
        individual: bool,
    ) -> impl Iterator<Item = (Range<f64>, Range<f64>, Range<usize>)> + '_ {
        let (mut a, mut b, mut i) = (0., 0., 0);
        std::iter::from_fn(move || {
            while let Some(&[len, ins]) = self.0.get(i) {
                let start = i;
                i += 1;
                if ins < 0. {
                    a += len;
                    b += len;
                    continue;
                }
                let (aa, bb) = (a, b);
                a += len;
                b += ins;
                while !individual && let Some(&[len, ins]) = self.0.get(i) {
                    if ins < 0. {
                        break;
                    }
                    a += len;
                    b += ins;
                    i += 1;
                }
                return Some((aa..a, bb..b, start..i));
            }
            None
        })
    }
    pub fn changed_ranges(
        &self,
        individual: bool,
    ) -> impl Iterator<Item = (Range<f64>, Range<f64>)> + '_ {
        self.groups(individual).map(|(a, b, _)| (a, b))
    }
    pub fn touches_range(&self, from: f64, to: f64) -> crate::RangeTouch {
        let mut pos = 0f64;
        for &[len, ins] in &self.0 {
            if pos > to || pos.is_nan() || to.is_nan() {
                break;
            }
            let end = pos + len;
            if ins >= 0. && end >= from {
                return if pos < from && end > to {
                    crate::RangeTouch::Cover
                } else {
                    crate::RangeTouch::Touch
                };
            }
            pos = end;
        }
        crate::RangeTouch::None
    }
    fn checked_sections(&self) -> Result<Vec<(usize, Option<usize>)>, EditError> {
        let (mut a, mut b) = (0usize, 0usize);
        fn advance(pos: &mut usize, n: usize) -> Result<(), EditError> {
            let rounded = *pos as f64 + n as f64;
            *pos = pos.checked_add(n).ok_or(EditError::LengthOverflow)?;
            if index(rounded)? == *pos {
                Ok(())
            } else {
                Err(EditError::LengthOverflow)
            }
        }
        self.0
            .iter()
            .map(|&[n, i]| {
                let n = index(n)?;
                let i = if i == -1. { None } else { Some(index(i)?) };
                advance(&mut a, n)?;
                advance(&mut b, i.unwrap_or(n))?;
                Ok((n, i))
            })
            .collect()
    }
    pub fn to_checked(&self) -> Result<unit::ChangeDesc, EditError> {
        unit::ChangeDesc::from_wire_sections(self.checked_sections()?)
    }
}
impl unit::ChangeDesc {
    /// Map an external Number coordinate through a checked editor transaction,
    /// without copying its sections. The result is not a checked text index.
    pub fn map_pos_number(
        &self,
        pos: f64,
        assoc: f64,
        mode: MapMode,
    ) -> Result<Option<f64>, EditError> {
        ChangeDesc::map_sections(self.sections().map(number_pair), pos, assoc, mode)
    }
}
fn number_pair((n, i): (usize, Option<usize>)) -> [f64; 2] {
    [n as f64, i.map_or(-1., |i| i as f64)]
}
impl From<&unit::ChangeDesc> for ChangeDesc {
    fn from(d: &unit::ChangeDesc) -> Self {
        Self(d.sections().map(number_pair).collect())
    }
}

/// Geometry and inserted line strings for wire interchange or numeric edits.
#[derive(Clone, Debug)]
pub struct ChangeSet {
    desc: ChangeDesc,
    inserts: Vec<Option<Text>>,
}
impl ChangeSet {
    pub fn desc(&self) -> &ChangeDesc {
        &self.desc
    }
    fn new(sections: Vec<(f64, Option<Text>)>) -> Self {
        let (pairs, inserts) = sections
            .into_iter()
            .map(|(n, t)| ([n, t.as_ref().map_or(-1., Text::length)], t))
            .unzip();
        Self {
            desc: ChangeDesc(pairs),
            inserts,
        }
    }
    /// Build a single replacement, retaining the inserted Text's reported length.
    pub fn replace(length: f64, from: f64, to: f64, insert: Text) -> Result<Self, EditError> {
        if from > to || from < 0. || to > length {
            return Err(EditError::InvalidRange);
        }
        let mut sections = vec![];
        if from == to && insert.length() == 0. {
            if length > 0. {
                sections.push((length, None));
            }
        } else {
            if from > 0. {
                sections.push((from, None));
            }
            sections.push((to - from, Some(insert)));
            if to < length {
                sections.push((length - to, None));
            }
        }
        Ok(Self::new(sections))
    }
    pub fn from_json(s: &str) -> Result<Self, Error> {
        let mut sections = Vec::new();
        for p in wire::array(parse(s)?, SET)? {
            if p.get().starts_with('[') {
                let a = wire::array(p, SET)?;
                let (n, lines) = a.split_first().ok_or(SET)?;
                sections.push((number(n, SET)?, Some(wire::read_lines(lines, SET)?.into())));
            } else {
                sections.push((number(p, SET)?, None));
            }
        }
        Ok(Self::new(sections))
    }
    /// A malformed inverse can reference a missing insertion. The pin throws
    /// TypeError on serialization, not when it constructs that inverse.
    pub fn to_json(&self) -> Result<String, Error> {
        let mut out = String::from("[");
        let last = self.inserts.iter().rposition(Option::is_some);
        for (idx, (&[n, i], t)) in self.desc.0.iter().zip(&self.inserts).enumerate() {
            if idx > 0 {
                out.push(',');
            }
            if i < 0. {
                out.push_str(&json(n));
            } else {
                out.push('[');
                out.push_str(&json(n));
                if i != 0. {
                    let lines = match t {
                        Some(t) => t.to_lines(),
                        None if last.is_some_and(|last| idx < last) => vec![vec![]],
                        None => return Err(Error::TypeError),
                    };
                    for line in lines {
                        out.push(',');
                        unit::write_json_string(&mut out, line).unwrap();
                    }
                }
                out.push(']');
            }
        }
        out.push(']');
        Ok(out)
    }
    pub fn to_checked(&self) -> Result<unit::ChangeSet, EditError> {
        let sections = self
            .desc
            .checked_sections()?
            .into_iter()
            .zip(&self.inserts)
            .map(|((old, len), t)| {
                let doc = t.as_ref().map(Text::to_checked).transpose()?;
                if doc.as_ref().map(unit::Text::len) != len {
                    return Err(EditError::InvalidRange);
                }
                Ok((old, doc))
            })
            .collect::<Result<_, _>>()?;
        unit::ChangeSet::from_wire_sections(sections)
    }
    /// As in the pin, inversion slices the supplied document; unlike apply,
    /// it does not require that document to have the original length.
    pub fn invert(&self, doc: &Text) -> Self {
        let mut pos = 0.;
        let inserts = self
            .desc
            .0
            .iter()
            .map(|&[n, i]| {
                let t = if i >= 0. && n != 0. && !n.is_nan() {
                    Some(doc.slice(pos, Some(pos + n)))
                } else if i >= 0. {
                    Some(Text::default())
                } else {
                    None
                };
                pos += n;
                t
            })
            .collect();
        Self {
            desc: ChangeDesc(
                self.desc
                    .0
                    .iter()
                    .map(|&[n, i]| if i >= 0. { [i, n] } else { [n, i] })
                    .collect(),
            ),
            inserts,
        }
    }
    pub fn iter_changes(
        &self,
        individual: bool,
    ) -> impl Iterator<Item = Result<(Range<f64>, Range<f64>, Text), super::LineQueryError>> + '_
    {
        self.desc.groups(individual).map(|(a, b, sections)| {
            let mut text = Text::default();
            for i in sections {
                let length = self.desc.0[i][1];
                if length != 0. && !length.is_nan() {
                    text = text.append(
                        self.inserts[i]
                            .as_ref()
                            .ok_or(super::LineQueryError::TypeError)?,
                    )?;
                }
            }
            Ok((a, b, text))
        })
    }
    pub fn apply(&self, before: &Text) -> Result<Text, super::LineQueryError> {
        if self.desc.length() != before.length() {
            return Err(super::LineQueryError::RangeError);
        }
        let mut doc = before.clone();
        for change in self.iter_changes(false) {
            let (a, b, joined) = change?;
            doc = doc.replace(b.start, b.start + (a.end - a.start), &joined)?;
        }
        Ok(doc)
    }
}
impl From<&unit::ChangeSet> for ChangeSet {
    fn from(c: &unit::ChangeSet) -> Self {
        Self::new(
            c.sections()
                .map(|(n, t)| (n as f64, t.cloned().map(Text::from)))
                .collect(),
        )
    }
}
