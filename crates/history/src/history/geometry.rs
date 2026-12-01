use std::ops::Range;

use crate::{ChangeSet, EditError, SerializationError, Text};

/// Private coordinates for a lazy branch. Known spans use their exact byte
/// offsets; opaque spans use only their saved logical UTF-16 width. An opaque
/// span is never materialized as text. Unchanged map sections carry the same
/// spans on both sides, so the section transforms can use these private offsets.
/// Once the opaque spans are mapped away, reachable offsets are native again.
#[derive(Clone, Debug)]
pub(super) enum Geometry {
    Known(Text),
    Opaque(usize),
    Mixed { len: usize, spans: Vec<Self> },
}

impl Default for Geometry {
    fn default() -> Self {
        Self::Known(Text::default())
    }
}

impl Geometry {
    pub fn opaque(width: usize) -> Self {
        if width == 0 {
            Self::default()
        } else {
            Self::Opaque(width)
        }
    }

    pub fn known(&self) -> Option<&Text> {
        match self {
            Self::Known(text) => Some(text),
            _ => None,
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Known(text) => text.len(),
            Self::Opaque(len) | Self::Mixed { len, .. } => *len,
        }
    }

    fn spans(&self) -> &[Self] {
        match self {
            Self::Mixed { spans, .. } => spans,
            _ => std::slice::from_ref(self),
        }
    }

    fn ranges(&self) -> impl Iterator<Item = (usize, &Self)> {
        self.spans().iter().scan(0, |start, span| {
            let at = *start;
            *start += span.len();
            Some((at, span))
        })
    }

    pub fn append(&mut self, tail: Self) -> Result<(), EditError> {
        if tail.len() == 0 {
            return Ok(());
        }
        if self.len() == 0 {
            *self = tail;
            return Ok(());
        }
        if let (Self::Known(left), Self::Known(right)) = (&mut *self, &tail) {
            *left = left.append_text(right)?;
            return Ok(());
        }
        let len = self
            .len()
            .checked_add(tail.len())
            .ok_or(EditError::LengthOverflow)?;
        let mut spans = match std::mem::take(self) {
            Self::Mixed { spans, .. } => spans,
            span => vec![span],
        };
        let mut push = |span| -> Result<(), EditError> {
            match (spans.last_mut(), span) {
                (Some(Self::Known(left)), Self::Known(right)) => {
                    *left = left.append_text(&right)?
                }
                (Some(Self::Opaque(left)), Self::Opaque(right)) => *left += right,
                (_, span) => spans.push(span),
            }
            Ok(())
        };
        match tail {
            Self::Mixed { spans, .. } => {
                for span in spans {
                    push(span)?;
                }
            }
            span => push(span)?,
        }
        *self = Self::Mixed { len, spans };
        Ok(())
    }

    pub fn slice(&self, range: Range<usize>) -> Result<Self, EditError> {
        if let Self::Known(text) = self {
            return text
                .slice_owned(range)
                .map(Self::Known)
                .ok_or(EditError::InvalidRange);
        }
        if range.start > range.end
            || !self.is_boundary(range.start, false)
            || !self.is_boundary(range.end, false)
        {
            return Err(EditError::InvalidRange);
        }
        if range == (0..self.len()) {
            return Ok(self.clone());
        }
        let mut result = Self::default();
        for (start, span) in self.ranges() {
            if start >= range.end {
                break;
            }
            let end = (start + span.len()).min(range.end);
            let from = start.max(range.start);
            if from < end {
                result.append(match span {
                    Self::Known(text) => Self::Known(
                        text.slice_owned(from - start..end - start)
                            .ok_or(EditError::InvalidRange)?,
                    ),
                    Self::Opaque(_) => Self::Opaque(end - from),
                    Self::Mixed { .. } => unreachable!("geometry spans are flat"),
                })?;
            }
        }
        Ok(result)
    }

    pub fn apply(&self, changes: &ChangeSet) -> Result<Self, EditError> {
        if let Self::Known(text) = self {
            let mut target = text.clone();
            changes.apply_to(&mut target)?;
            return Ok(Self::Known(target));
        }
        let desc = changes.desc(self.len())?;
        let mut result = Self::default();
        let mut pos = 0;
        for (range, insert) in changes.text_changes() {
            result.append(self.slice(pos..range.start)?)?;
            result.append(Self::Known(insert.clone()))?;
            pos = range.end;
        }
        result.append(self.slice(pos..self.len())?)?;
        debug_assert_eq!(result.len(), desc.new_length());
        Ok(result)
    }

    // Check positions in known text, including the interior of raw CRLF.
    // An opaque interior has no known scalar boundaries to check.
    pub fn is_boundary(&self, pos: usize, logical: bool) -> bool {
        if pos > self.len() {
            return false;
        }
        for (start, span) in self.ranges() {
            if pos < start + span.len() {
                return match span {
                    Self::Known(text) => {
                        let pos = pos - start;
                        text.is_char_boundary(pos) && !(logical && text.splits_raw_crlf(pos))
                    }
                    _ => true,
                };
            }
        }
        true
    }

    pub fn width(&self, range: Range<usize>) -> Result<usize, SerializationError> {
        if range.start > range.end
            || !self.is_boundary(range.start, true)
            || !self.is_boundary(range.end, true)
        {
            return Err(EditError::InvalidRange.into());
        }
        let mut width = 0;
        for (start, span) in self.ranges() {
            if start >= range.end {
                break;
            }
            let end = (start + span.len()).min(range.end);
            let from = start.max(range.start);
            if from < end {
                width += match span {
                    Self::Known(text) => logical_width(text, from - start..end - start)?,
                    _ => end - from,
                };
            }
        }
        Ok(width)
    }

    /// Advance by logical UTF-16 units, returning a private offset.
    pub fn end_at(&self, start: usize, mut units: usize) -> Result<usize, SerializationError> {
        if !self.is_boundary(start, true) {
            return Err(EditError::InvalidRange.into());
        }
        if units == 0 {
            return Ok(start);
        }
        for (at, span) in self.ranges() {
            let from = start.max(at);
            let end = at + span.len();
            if end <= from {
                continue;
            }
            if let Self::Known(text) = span {
                let mut cursor = text
                    .cursor_range(from - at, text.len())
                    .ok_or(EditError::InvalidRange)?;
                let mut pos = from;
                while let Some(part) = cursor.next() {
                    if cursor.line_break() {
                        units -= 1;
                        pos += part.len();
                        if units == 0 {
                            return Ok(pos);
                        }
                    } else {
                        for ch in part.chars() {
                            units = units
                                .checked_sub(ch.len_utf16())
                                .ok_or(EditError::InvalidRange)?;
                            pos += ch.len_utf8();
                            if units == 0 {
                                return Ok(pos);
                            }
                        }
                    }
                }
            } else if units <= end - from {
                return Ok(from + units);
            } else {
                units -= end - from;
            }
        }
        Err(EditError::MismatchedLength.into())
    }
}

// Like LogicalUtf16, use indexed endings rather than raw LF bytes.
fn logical_width(text: &Text, range: Range<usize>) -> Result<usize, SerializationError> {
    let mut cursor = text
        .cursor_range(range.start, range.end)
        .ok_or(EditError::InvalidRange)?;
    let mut width = 0;
    while let Some(part) = cursor.next() {
        width += if cursor.line_break() {
            1
        } else {
            part.encode_utf16().count()
        };
    }
    Ok(width)
}
