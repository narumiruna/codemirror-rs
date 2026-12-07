use super::{ChangeDesc, Error, index, max, min, number, parse, uint32};
use crate::{
    Assoc, EditError, MapMode, SerializationError,
    js_number::json,
    utf16::{self as unit, wire},
};
use serde_json::value::RawValue;

const INVALID: SerializationError = SerializationError::InvalidFormat("numeric editor selection");

/// Stored Number endpoints. Mapping may cross the two stored boundaries;
/// direction and metadata still refer to the original range.
#[derive(Clone, Copy, Debug)]
pub struct SelectionRange {
    pub from: f64,
    pub to: f64,
    flags: u32,
    pub goal_column: Option<f64>,
}
impl SelectionRange {
    pub fn new(anchor: f64, head: f64) -> Self {
        Self::range(anchor, head, None, None, 0.)
    }
    pub fn range(
        anchor: f64,
        head: f64,
        goal_column: Option<f64>,
        bidi: Option<f64>,
        mut assoc: f64,
    ) -> Self {
        let mut flags = bidi.map_or(7, |l| uint32(min(6., l)));
        if (assoc == 0. || assoc.is_nan()) && anchor != head {
            assoc = if head < anchor { 1. } else { -1. };
        }
        if assoc != 0. && !assoc.is_nan() {
            flags |= if assoc < 0. { 8 } else { 16 };
        }
        let (from, to) = if head < anchor {
            flags |= 32;
            (head, anchor)
        } else {
            (anchor, head)
        };
        Self {
            from,
            to,
            flags,
            goal_column,
        }
    }
    pub fn cursor(pos: f64, assoc: f64, bidi: Option<f64>, goal_column: Option<f64>) -> Self {
        let flags = bidi.map_or(7, |l| uint32(min(6., l)))
            | if assoc == 0. {
                0
            } else if assoc < 0. {
                8
            } else {
                16
            };
        Self {
            from: pos,
            to: pos,
            flags,
            goal_column,
        }
    }
    pub fn undirectional_range(from: f64, to: f64) -> Self {
        Self {
            from,
            to,
            flags: 64,
            goal_column: None,
        }
    }
    pub fn anchor(self) -> f64 {
        if self.inverted() { self.to } else { self.from }
    }
    pub fn head(self) -> f64 {
        if self.inverted() { self.from } else { self.to }
    }
    pub(in crate::utf16) fn inverted(self) -> bool {
        self.flags & 32 != 0
    }
    pub fn undirectional(self) -> bool {
        self.flags & 64 != 0
    }
    pub fn bidi_level(self) -> Option<u8> {
        let l = (self.flags & 7) as u8;
        (l != 7).then_some(l)
    }
    pub fn assoc(self) -> Option<Assoc> {
        if self.flags & 8 != 0 {
            Some(Assoc::Before)
        } else if self.flags & 16 != 0 {
            Some(Assoc::After)
        } else {
            None
        }
    }
    pub fn is_empty(self) -> bool {
        self.from == self.to
    }
    pub fn equals(self, other: Self, include_assoc: bool) -> bool {
        self.anchor() == other.anchor()
            && self.head() == other.head()
            && self.goal_column == other.goal_column
            && (!include_assoc || !self.is_empty() || self.assoc() == other.assoc())
    }
    pub fn extend(self, from: f64, to: f64, assoc: f64) -> Self {
        let a = self.anchor();
        if from <= a && to >= a {
            Self::range(from, to, None, None, assoc)
        } else {
            Self::range(
                a,
                if (from - a).abs() > (to - a).abs() {
                    from
                } else {
                    to
                },
                None,
                None,
                assoc,
            )
        }
    }
    pub fn map(self, changes: &ChangeDesc, assoc: f64) -> Result<Self, EditError> {
        let map = |p, a| {
            changes
                .map_pos(p, a, MapMode::Simple)
                .map(|p| p.expect("simple mapping"))
        };
        let (from, to) = if self.is_empty() {
            let p = map(self.from, assoc)?;
            (p, p)
        } else {
            (map(self.from, 1.)?, map(self.to, -1.)?)
        };
        Ok(if from == self.from && to == self.to {
            self
        } else {
            Self { from, to, ..self }
        })
    }
    pub fn to_json(self) -> String {
        format!(
            "{{\"anchor\":{},\"head\":{}}}",
            json(self.anchor()),
            json(self.head())
        )
    }
    pub fn from_json(s: &str) -> Result<Self, Error> {
        Ok(Self::read(parse(s)?)?)
    }
    fn read(s: &RawValue) -> Result<Self, SerializationError> {
        let [Some(a), Some(h)] = wire::fields(s, ["anchor", "head"], INVALID)? else {
            return Err(INVALID);
        };
        Ok(Self::new(number(a, INVALID)?, number(h, INVALID)?))
    }
    pub fn to_checked(self) -> Result<unit::SelectionRange, EditError> {
        if self.from.to_bits() == (-0.0f64).to_bits() || self.to.to_bits() == (-0.0f64).to_bits() {
            return Err(EditError::InvalidSelection);
        }
        Ok(unit::SelectionRange::from_numeric(
            self,
            index(self.from)?,
            index(self.to)?,
        ))
    }
}
impl From<unit::SelectionRange> for SelectionRange {
    fn from(r: unit::SelectionRange) -> Self {
        Self {
            from: r.from() as f64,
            to: r.to() as f64,
            goal_column: r.goal_column(),
            flags: u32::from(r.bidi_level().unwrap_or(7))
                | match r.assoc() {
                    None => 0,
                    Some(Assoc::Before) => 8,
                    Some(Assoc::After) => 16,
                }
                | if r.is_inverted() { 32 } else { 0 }
                | if r.undirectional() { 64 } else { 0 },
        }
    }
}

/// Unlike checked selections, JSON may contain a non-index `main`. Lookup
/// then returns `None` (JavaScript `undefined`), not the first range.
#[derive(Clone, Debug)]
pub struct EditorSelection {
    ranges: Vec<Option<SelectionRange>>,
    main: f64,
}
impl EditorSelection {
    /// `as_single` can produce one undefined element from a missing main.
    pub fn ranges(&self) -> &[Option<SelectionRange>] {
        &self.ranges
    }
    pub fn main_index(&self) -> f64 {
        self.main
    }
    pub fn main(&self) -> Option<SelectionRange> {
        self.ranges.get(index(self.main).ok()?).copied().flatten()
    }
    pub fn single(anchor: f64, head: f64) -> Self {
        Self {
            ranges: vec![Some(SelectionRange::new(anchor, head))],
            main: 0.,
        }
    }
    pub fn create(ranges: Vec<SelectionRange>, main: f64) -> Result<Self, EditError> {
        if ranges.is_empty() {
            return Err(EditError::InvalidSelection);
        }
        let mut pos = 0.;
        let normalize = ranges.iter().any(|r| {
            let overlaps = if r.is_empty() {
                r.from <= pos
            } else {
                r.from < pos
            };
            pos = r.to;
            overlaps
        });
        if !normalize {
            return Ok(Self {
                ranges: ranges.into_iter().map(Some).collect(),
                main,
            });
        }
        let mut sorted: Vec<_> = ranges.into_iter().enumerate().collect();
        // Subtraction is not a consistent sort comparator when a boundary is
        // NaN. JS leaves the resulting order implementation-defined. Keep NaNs
        // in place and sort the ordered runs. Never give Rust a non-total order.
        for run in sorted.split_mut(|(_, r)| r.from.is_nan()) {
            run.sort_by(|(_, a), (_, b)| a.from.partial_cmp(&b.from).unwrap());
        }
        let mut result: Vec<SelectionRange> = Vec::new();
        let mut primary = -1.;
        for (idx, r) in sorted {
            if let Some(prev) = result.last_mut()
                && if r.is_empty() {
                    r.from <= prev.to
                } else {
                    r.from < prev.to
                }
            {
                let (a, b) = (prev.from, max(r.to, prev.to));
                *prev = if r.anchor() > r.head() {
                    SelectionRange::new(b, a)
                } else {
                    SelectionRange::new(a, b)
                };
            } else {
                result.push(r);
            }
            if idx as f64 == main {
                primary = (result.len() - 1) as f64;
            }
        }
        Ok(Self {
            ranges: result.into_iter().map(Some).collect(),
            main: primary,
        })
    }
    pub fn equals(&self, other: &Self, include_assoc: bool) -> Result<bool, Error> {
        if self.main != other.main || self.ranges.len() != other.ranges.len() {
            return Ok(false);
        }
        for (a, b) in self.ranges.iter().zip(&other.ranges) {
            if !a
                .ok_or(Error::TypeError)?
                .equals(b.ok_or(Error::TypeError)?, include_assoc)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
    pub fn map(&self, changes: &ChangeDesc, assoc: f64) -> Result<Self, Error> {
        if changes.is_empty() {
            return Ok(self.clone());
        }
        let ranges = self
            .ranges
            .iter()
            .map(|r| Ok(r.ok_or(Error::TypeError)?.map(changes, assoc)?))
            .collect::<Result<_, Error>>()?;
        Ok(Self::create(ranges, self.main)?)
    }
    pub fn add_range(&self, r: SelectionRange, make_main: bool) -> Result<Self, Error> {
        let mut ranges = vec![r];
        for s in &self.ranges {
            ranges.push(s.ok_or(Error::TypeError)?);
        }
        Ok(Self::create(
            ranges,
            if make_main { 0. } else { self.main + 1. },
        )?)
    }
    pub fn replace_range(&self, r: SelectionRange, which: Option<f64>) -> Result<Self, Error> {
        let mut ranges = self.ranges.clone();
        if let Ok(i) = index(which.unwrap_or(self.main))
            && i < (u32::MAX as usize)
        {
            match i.cmp(&ranges.len()) {
                std::cmp::Ordering::Less => ranges[i] = Some(r),
                std::cmp::Ordering::Equal => ranges.push(Some(r)),
                std::cmp::Ordering::Greater => return Err(Error::TypeError),
            }
        }
        Ok(Self::create(
            ranges
                .into_iter()
                .collect::<Option<_>>()
                .ok_or(Error::TypeError)?,
            self.main,
        )?)
    }
    pub fn to_json(&self) -> Result<String, Error> {
        Ok(format!(
            "{{\"ranges\":[{}],\"main\":{}}}",
            self.ranges
                .iter()
                .map(|r| Ok(r.ok_or(Error::TypeError)?.to_json()))
                .collect::<Result<Vec<_>, Error>>()?
                .join(","),
            json(self.main)
        ))
    }
    pub fn from_json(s: &str) -> Result<Self, Error> {
        let [Some(r), Some(m)] = wire::fields(parse(s)?, ["ranges", "main"], INVALID)? else {
            return Err(Error::RangeError);
        };
        let r = wire::array(r, INVALID)?;
        let main = number(m, INVALID)?;
        if main >= r.len() as f64 {
            return Err(Error::RangeError);
        }
        Ok(Self {
            ranges: r
                .into_iter()
                .map(|r| SelectionRange::read(r).map(Some))
                .collect::<Result<_, _>>()?,
            main,
        })
    }
    pub fn to_checked(&self) -> Result<unit::EditorSelection, EditError> {
        if self.main.to_bits() == (-0.0f64).to_bits() {
            return Err(EditError::InvalidSelection);
        }
        unit::EditorSelection::from_wire_ranges(
            self.ranges
                .iter()
                .map(|r| r.ok_or(EditError::InvalidSelection)?.to_checked())
                .collect::<Result<_, _>>()?,
            index(self.main)?,
        )
    }
    pub fn as_single(&self) -> Self {
        if self.ranges.len() == 1 {
            return self.clone();
        }
        Self {
            ranges: vec![self.main()],
            main: 0.,
        }
    }
}
impl From<&unit::EditorSelection> for EditorSelection {
    fn from(s: &unit::EditorSelection) -> Self {
        Self {
            ranges: s
                .ranges()
                .iter()
                .copied()
                .map(|r| Some(SelectionRange::from(r)))
                .collect(),
            main: s.main_index() as f64,
        }
    }
}
