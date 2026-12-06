use std::ops;

use serde_json::{Value, json};

use crate::{Text, utf16};

use super::LspError;

const MAX_UINTEGER: u32 = i32::MAX as u32;

pub(super) fn coordinate(value: usize) -> Result<u32, LspError> {
    u32::try_from(value)
        .ok()
        .filter(|&number| number <= MAX_UINTEGER)
        .ok_or(LspError::PositionOverflow)
}

/// A zero-based line and a UTF-16 code unit offset within that line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

/// A half-open range in LSP coordinates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

impl TryFrom<&Value> for Position {
    type Error = LspError;

    fn try_from(value: &Value) -> Result<Self, Self::Error> {
        let invalid = LspError::InvalidFormat("Position");
        let field = |name| {
            value
                .get(name)
                .and_then(Value::as_u64)
                .and_then(|number| u32::try_from(number).ok())
                .filter(|&number| number <= MAX_UINTEGER)
                .ok_or(invalid.clone())
        };
        Ok(Self {
            line: field("line")?,
            character: field("character")?,
        })
    }
}

impl TryFrom<&Value> for Range {
    type Error = LspError;

    fn try_from(value: &Value) -> Result<Self, Self::Error> {
        let invalid = LspError::InvalidFormat("Range");
        Ok(Self {
            start: value
                .get("start")
                .ok_or_else(|| invalid.clone())?
                .try_into()?,
            end: value.get("end").ok_or(invalid)?.try_into()?,
        })
    }
}

impl Range {
    pub(super) fn to_json(self) -> Value {
        let position = |pos: Position| json!({"line": pos.line, "character": pos.character});
        json!({"start": position(self.start), "end": position(self.end)})
    }
}

/// Locate a code unit offset on a stored line. Offsets past EOF have no position.
pub(super) fn unit_position(
    doc: &utf16::Text,
    offset: usize,
) -> Result<Option<Position>, LspError> {
    doc.line_at(offset)
        .map(|line| {
            Ok(Position {
                line: coordinate(line.number - 1)?,
                character: coordinate(offset - line.range.start)?,
            })
        })
        .transpose()
}

pub(super) fn unit_offset(doc: &utf16::Text, position: Position) -> Result<usize, LspError> {
    let invalid = LspError::InvalidPosition(position);
    if position.line > MAX_UINTEGER || position.character > MAX_UINTEGER {
        return Err(invalid);
    }
    let line = doc
        .line(position.line as usize + 1)
        .ok_or(invalid.clone())?;
    let column = position.character as usize;
    if column > line.range.len() {
        return Err(invalid);
    }
    Ok(line.range.start + column)
}

/// Resolve an LSP range against stored lines. Every code unit boundary is
/// valid, including inside a surrogate pair.
pub(super) fn unit_range(doc: &utf16::Text, range: Range) -> Result<ops::Range<usize>, LspError> {
    let start = unit_offset(doc, range.start)?;
    let end = unit_offset(doc, range.end)?;
    if start > end {
        return Err(LspError::ReversedRange(range));
    }
    Ok(start..end)
}

/// An index of one text snapshot for converting between byte and LSP positions.
///
/// [`Self::new`] reads protocol text, not the logical lines in [`Text`]. LF,
/// CRLF, and lone CR end lines. This includes a final empty line after an ending.
#[derive(Debug)]
pub struct PositionIndex<'a> {
    source: &'a str,
    lines: Vec<ops::Range<usize>>,
}

impl<'a> PositionIndex<'a> {
    pub fn new(text: &'a Text) -> Self {
        let source = text.as_str();
        let mut breaks = source.match_indices(['\r', '\n']).peekable();
        let mut lines = Vec::new();
        let mut start = 0;
        while let Some((at, ending)) = breaks.next() {
            lines.push(start..at);
            start = at + 1;
            if ending == "\r" && breaks.peek() == Some(&(start, "\n")) {
                breaks.next();
                start += 1;
            }
        }
        lines.push(start..source.len());
        Self { source, lines }
    }

    /// Use the editor's recorded boundaries rather than splitting its bytes.
    pub(super) fn from_logical_lines(text: &'a Text) -> Self {
        let mut lines = Vec::with_capacity(text.line_count());
        let mut cursor = text.cursor();
        let (mut start, mut at) = (0, 0);
        while let Some(part) = cursor.next() {
            let end = at + part.len();
            if cursor.line_break() {
                lines.push(start..at);
                start = end;
            }
            at = end;
        }
        lines.push(start..at);
        Self {
            source: text.as_str(),
            lines,
        }
    }

    pub(super) fn with_unit_starts(&self) -> UnitStarts<'_, 'a> {
        let mut start = 0;
        let starts = self
            .lines
            .iter()
            .map(|line| {
                let offset = start;
                start += self.source[line.clone()].encode_utf16().count() + 1;
                offset
            })
            .collect();
        UnitStarts {
            index: self,
            starts,
        }
    }

    /// Return a UTF-8 byte offset. Reject columns past the end of a line or
    /// inside a surrogate pair. Do not clamp a position.
    pub fn offset(&self, position: Position) -> Result<usize, LspError> {
        let invalid = LspError::InvalidPosition(position);
        if position.line > MAX_UINTEGER || position.character > MAX_UINTEGER {
            return Err(invalid);
        }
        let Some(line) = self.lines.get(position.line as usize) else {
            return Err(invalid);
        };
        let mut remaining = position.character as usize;
        for (offset, ch) in self.source[line.clone()].char_indices() {
            if remaining == 0 {
                return Ok(line.start + offset);
            }
            let Some(rest) = remaining.checked_sub(ch.len_utf16()) else {
                return Err(invalid);
            };
            remaining = rest;
        }
        if remaining == 0 {
            Ok(line.end)
        } else {
            Err(invalid)
        }
    }

    /// Return an LSP position. Reject offsets inside a CRLF ending or a UTF-8 character.
    pub fn position(&self, offset: usize) -> Result<Position, LspError> {
        let number = self.lines.partition_point(|line| line.start <= offset) - 1;
        let line = &self.lines[number];
        let prefix = self.source[line.clone()]
            .get(..offset - line.start)
            .ok_or(LspError::InvalidByteOffset(offset))?;
        Ok(Position {
            line: coordinate(number)?,
            character: coordinate(prefix.encode_utf16().count())?,
        })
    }
}

pub(super) struct UnitStarts<'a, 'text> {
    index: &'a PositionIndex<'text>,
    starts: Vec<usize>,
}

impl UnitStarts<'_, '_> {
    pub(super) fn width(&self, range: ops::Range<usize>) -> Result<usize, LspError> {
        Ok(self.unit(range.end)? - self.unit(range.start)?)
    }

    pub(super) fn unit(&self, byte: usize) -> Result<usize, LspError> {
        let pos = self.index.position(byte)?;
        Ok(self.starts[pos.line as usize] + pos.character as usize)
    }

    pub(super) fn byte(&self, unit: usize) -> Result<usize, LspError> {
        let index = self.starts.partition_point(|&start| start <= unit) - 1;
        let coordinate = |value| u32::try_from(value).map_err(|_| LspError::PositionOverflow);
        self.index.offset(Position {
            line: coordinate(index)?,
            character: coordinate(unit - self.starts[index])?,
        })
    }
}
