//! State 6.7.6 APIs with JavaScript Number coordinates. These values can
//! retain fractional geometry. Convert explicitly before using checked edits.
//!
//! `From` a native offset uses the JavaScript Number rounding rule. In the
//! other direction `to_checked` rejects negative, fractional, non-finite, or
//! oversized indices. Integer offsets do not distinguish `-0` from `0`.
//!
//! ```
//! use codemirror_state::utf16::{self, numeric};
//! let doc = utf16::Text::from_units(&[97, 98]).unwrap();
//! let sample = numeric::Text::from(doc).slice(0.5, Some(1.0));
//! assert_eq!(sample.to_json(), r#"["a"]"#); // stored units
//! assert_eq!(sample.length(), 0.5);          // reported length
//! assert!(sample.slice_string(0., None, &[10]).is_empty());
//! assert!(sample.to_checked().is_err());    // not a one-unit editor slice
//! ```

mod changes;
mod document;
mod fields;
mod range_edit;
mod selection;
mod snapshot;
mod text;
mod transaction;
pub use crate::range_set::numeric::{
    MarkerCursor, Range, RangeFilter, RangeSet, RangeSetBuilder, SpanIterator,
};
pub use changes::{ChangeDesc, ChangeSet, TransformError};
pub use document::{Chunk, Line, LineCursor, RangeCursor, Text, TextCursor};
pub use fields::{
    EditorState, FieldRegistration, FieldUpdate, SnapshotIdentity, StateContext, StateField,
    TransactionPlan,
};
pub use range_edit::RangeEdit;
pub use selection::{EditorSelection, SelectionRange};
pub use snapshot::StateSnapshot;
pub use transaction::{EffectMapping, PreparedTransaction};

use crate::{EditError, SerializationError};
use serde_json::value::RawValue;

/// Exception class at the JavaScript boundary. Invalid JSON syntax differs
/// from valid JSON that the State decoder rejects.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Error {
    SyntaxError,
    /// A callback or dependency failed rather than yielding a state.
    Configuration(crate::ConfigurationError),
    RangeError,
    TypeError,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}
impl From<SerializationError> for Error {
    fn from(e: SerializationError) -> Self {
        match e {
            SerializationError::Edit(e) => e.into(),
            _ => Self::RangeError,
        }
    }
}
impl From<crate::ConfigurationError> for Error {
    fn from(e: crate::ConfigurationError) -> Self {
        match e {
            crate::ConfigurationError::DuplicateCompartment
            | crate::ConfigurationError::MissingField => Self::RangeError,
            other => Self::Configuration(other),
        }
    }
}
impl From<TransformError> for Error {
    fn from(e: TransformError) -> Self {
        match e {
            TransformError::Text(e) => e.into(),
            _ => Self::RangeError,
        }
    }
}
impl From<Error> for EditError {
    fn from(e: Error) -> Self {
        match e {
            Error::Configuration(e) => e.into(),
            _ => Self::InvalidRange,
        }
    }
}
impl From<EditError> for Error {
    fn from(e: EditError) -> Self {
        match e {
            EditError::Configuration(e) => e.into(),
            _ => Self::RangeError,
        }
    }
}
impl From<LineQueryError> for Error {
    fn from(e: LineQueryError) -> Self {
        match e {
            LineQueryError::TypeError => Self::TypeError,
            LineQueryError::RangeError => Self::RangeError,
        }
    }
}
fn parse(s: &str) -> Result<&RawValue, Error> {
    serde_json::from_str(s).map_err(|_| Error::SyntaxError)
}

fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        if a == 0. && b == 0. {
            f64::from_bits(a.to_bits() | b.to_bits())
        } else {
            a.min(b)
        }
    }
}
fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        if a == 0. && b == 0. {
            f64::from_bits(a.to_bits() & b.to_bits())
        } else {
            a.max(b)
        }
    }
}
pub(super) fn index(n: f64) -> Result<usize, EditError> {
    if n >= 0. && n < 2f64.powi(usize::BITS as i32) && n.fract() == 0. {
        Ok(n as usize)
    } else {
        Err(EditError::InvalidRange)
    }
}
fn number(raw: &RawValue, err: SerializationError) -> Result<f64, SerializationError> {
    raw.get().parse().map_err(|_| err)
}
pub use text::{LineQueryError, line, line_at, slice_string};

use super::{cluster, columns};
use crate::Assoc;

fn uint32(n: f64) -> u32 {
    // Truncate, then reduce modulo 2^32. The non-finite remainder is NaN,
    // which casts to zero. A direct float-to-unsigned cast would saturate.
    (n.trunc() % 4294967296.0) as i64 as u32
}

/// Apply the pin's shifts and `String.fromCharCode`, even outside Unicode.
/// The branch at 65535 is not the size test at 65536.
pub fn from_code_point(code: f64) -> impl ExactSizeIterator<Item = u16> {
    let (units, len) = if code <= 65535.0 {
        ([uint32(code) as u16, 0], 1)
    } else {
        let bits = uint32(code - 65536.0) as i32;
        (
            [
                ((bits >> 10) + 0xd800) as u16,
                ((bits & 1023) + 0xdc00) as u16,
            ],
            2,
        )
    };
    units.into_iter().take(len)
}

/// Return 1 for numbers below 65536 and 2 otherwise, including for NaN.
pub fn code_point_size(code: f64) -> usize {
    if code < 65536.0 { 1 } else { 2 }
}

fn unit(text: &[u16], index: f64) -> Option<u16> {
    let i = index.trunc();
    // charCodeAt converts NaN to index zero, not to an absent code unit.
    if i < 0.0 {
        None
    } else {
        text.get(i as usize).copied()
    }
}

/// Read using `charCodeAt` at `pos` and (for a lead surrogate) at `pos + 1`.
/// Each read truncates its own index. An absent first unit produces NaN.
pub fn code_point_at(text: &[u16], pos: f64) -> f64 {
    let Some(first) = unit(text, pos) else {
        return f64::NAN;
    };
    if (0xd800..0xdc00).contains(&first)
        && pos + 1.0 != text.len() as f64
        && let Some(trail @ 0xdc00..=0xdfff) = unit(text, pos + 1.0)
    {
        return f64::from(
            0x10000 + ((u32::from(first) - 0xd800) << 10) + (u32::from(trail) - 0xdc00),
        );
    }
    f64::from(first)
}

/// Return the same numeric break as the pin, without clipping `pos`. `None`
/// means that the pin's loop would repeat without changing position.
pub fn find_cluster_break(text: &[u16], mut pos: f64, dir: Assoc, extending: bool) -> Option<f64> {
    let end = text.len() as f64;
    // The forward edge test returns the input, including negative zero.
    if pos == end && dir == Assoc::After {
        return Some(pos);
    }
    if pos >= 0.0 && pos <= end && pos.fract() == 0.0 {
        return super::find_cluster_break(text, pos as usize, dir, extending).map(|i| i as f64);
    }
    if dir == Assoc::After {
        return next(text, pos, extending);
    }
    while pos > 1.0 {
        // Above the string each ordinary probe reads NaN and advances two
        // units. Skip identical failed probes while unit decrements are exact.
        if pos > end + 3.0 && pos <= (1u64 << 53) as f64 {
            pos = end + 3.0 + pos.fract();
        }
        let found = next(text, pos - 2.0, extending)?;
        if found < pos {
            return Some(found);
        }
        let prev = pos - 1.0;
        if prev == pos {
            return None;
        }
        pos = prev;
    }
    Some(0.0)
}

fn next(text: &[u16], mut pos: f64, extending: bool) -> Option<f64> {
    let end = text.len() as f64;
    if pos == end {
        return Some(pos);
    }
    if matches!(unit(text, pos), Some(0xdc00..=0xdfff))
        && matches!(unit(text, pos - 1.0), Some(0xd800..=0xdbff))
    {
        pos -= 1.0;
    }
    let mut prev = code_point_at(text, pos);
    pos += code_point_size(prev) as f64;
    while pos < end {
        if extending && pos <= -3.0 {
            // Missing units produce NaN. The pin's extender table search
            // accepts NaN, so it advances two units until a read can succeed.
            if pos + 2.0 == pos {
                return None;
            }
            pos += 2.0;
            if pos <= -3.0 {
                if pos + 2.0 == pos {
                    return None;
                }
                pos = 0.0 + pos % 2.0;
            }
            prev = f64::NAN;
            continue;
        }
        let code = code_point_at(text, pos);
        const ZWJ: f64 = 0x200d as f64;
        if prev == ZWJ
            || code == ZWJ
            || extending && (code.is_nan() || cluster::is_extending(code as u32))
        {
            pos += code_point_size(code) as f64;
            prev = code;
        } else if cluster::is_regional_indicator(code as u32) {
            let mut odd = false;
            let mut i = pos - 2.0;
            while i >= 0.0 && cluster::is_regional_indicator(code_point_at(text, i) as u32) {
                odd = !odd;
                i -= 2.0;
            }
            if !odd {
                break;
            }
            pos += 2.0;
        } else {
            break;
        }
    }
    Some(pos)
}

fn stops(text: &[u16], size: f64, tabs_are_clusters: bool) -> impl Iterator<Item = (usize, f64)> {
    let mut col = 0.0;
    std::iter::once((0, col)).chain(columns::steps(text, tabs_are_clusters).map(
        move |(offset, tab)| {
            col += if tab { size - col % size } else { 1.0 };
            (offset, col)
        },
    ))
}

/// Count columns, including fractional tab stops and NaN from a zero tab size.
/// Use `None` for the default endpoint (the length in code units).
pub fn count_column(text: &[u16], tab_size: f64, to: Option<f64>) -> f64 {
    let end = to.unwrap_or(text.len() as f64);
    stops(text, tab_size, false)
        .find(|&(i, _)| end.is_nan() || i as f64 >= end || i == text.len())
        .unwrap()
        .1
}

/// Find the first offset at or beyond `column`; return -1 on a strict miss.
pub fn find_column(text: &[u16], column: f64, tab_size: f64, strict: bool) -> isize {
    stops(text, tab_size, true)
        .find(|&(_, n)| n >= column)
        .map_or(if strict { -1 } else { text.len() as isize }, |(i, _)| {
            i as isize
        })
}
