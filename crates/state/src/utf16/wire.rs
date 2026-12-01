//! JSON framing stays borrowed so strings can be read as code units, not scalars.

use std::fmt::Write;

use serde_json::value::RawValue;

use crate::{EditError, SerializationError};

use super::{ChangeDesc, ChangeSet, EditorSelection, EditorState, Text};

const TEXT: SerializationError = SerializationError::InvalidFormat("UTF-16 text");
const CHANGES: SerializationError = SerializationError::InvalidFormat("UTF-16 change set");
const DESCRIPTION: SerializationError =
    SerializationError::InvalidFormat("UTF-16 change description");
const STATE: SerializationError = SerializationError::InvalidFormat("UTF-16 editor state");
const SELECTION: SerializationError = SerializationError::InvalidFormat("UTF-16 editor selection");
const LF: u16 = b'\n' as u16;
const CR: u16 = b'\r' as u16;

impl Text {
    /// Encode the logical line array as JSON. Escape isolated surrogates.
    /// A CR or LF that is line content stays in its line string.
    pub fn to_json(&self) -> String {
        let mut out = String::from("[");
        for (index, line) in self.to_lines().into_iter().enumerate() {
            if index != 0 {
                out.push(',');
            }
            write_string(&mut out, line);
        }
        out.push(']');
        out
    }

    /// Decode a nonempty JSON array of line strings. Each `\uXXXX` escape
    /// reads one unit, even if it is an unpaired surrogate.
    pub fn from_json(json: &str) -> Result<Self, SerializationError> {
        let lines = array(raw(json, TEXT)?, TEXT)?;
        if lines.is_empty() {
            return Err(TEXT);
        }
        read_lines(&lines, TEXT)
    }
}

impl ChangeSet {
    /// Encode the exact sections in document order. An unchanged section is
    /// a unit count. A replacement is `[oldLength, ...insertedLines]`.
    pub fn to_json(&self) -> String {
        let mut out = String::from("[");
        for (index, (old, insert)) in self.sections().enumerate() {
            if index != 0 {
                out.push(',');
            }
            if let Some(insert) = insert {
                write!(out, "[{old}").unwrap();
                if !insert.is_empty() {
                    for line in insert.to_lines() {
                        out.push(',');
                        write_string(&mut out, line);
                    }
                }
                out.push(']');
            } else {
                write!(out, "{old}").unwrap();
            }
        }
        out.push(']');
        out
    }

    /// Decode sections without merging them. Unit counts are nonnegative
    /// integers. The sections determine the original document length;
    /// applying the changes checks that length against the document.
    pub fn from_json(json: &str) -> Result<Self, SerializationError> {
        let parts = array(raw(json, CHANGES)?, CHANGES)?;
        let sections = parts
            .into_iter()
            .map(|part| {
                if part.get().starts_with('[') {
                    let replacement = array(part, CHANGES)?;
                    let (old, lines) = replacement.split_first().ok_or(CHANGES)?;
                    Ok((count(old, CHANGES)?, Some(read_lines(lines, CHANGES)?)))
                } else {
                    Ok((count(part, CHANGES)?, None))
                }
            })
            .collect::<Result<_, SerializationError>>()?;
        Self::from_wire_sections(sections).map_err(|_| SerializationError::LengthOverflow)
    }
}

impl ChangeDesc {
    /// Encode alternating old and new lengths in units. An unchanged
    /// section uses `-1` for its new length.
    pub fn to_json(&self) -> String {
        let mut out = String::from("[");
        for (index, (old, new)) in self.sections().enumerate() {
            if index != 0 {
                out.push(',');
            }
            write!(out, "{old},").unwrap();
            if let Some(new) = new {
                write!(out, "{new}").unwrap();
            } else {
                out.push_str("-1");
            }
        }
        out.push(']');
        out
    }

    /// Decode and preserve the exact section lengths, including boundaries
    /// between adjacent sections of the same kind.
    pub fn from_json(json: &str) -> Result<Self, SerializationError> {
        let parts = array(raw(json, DESCRIPTION)?, DESCRIPTION)?;
        let (pairs, []) = parts.as_chunks::<2>() else {
            return Err(DESCRIPTION);
        };
        let sections = pairs
            .iter()
            .map(|[old, new]| {
                let old = count(old, DESCRIPTION)?;
                let new = if new.get() == "-1" {
                    None
                } else {
                    Some(count(new, DESCRIPTION)?)
                };
                Ok((old, new))
            })
            .collect::<Result<_, SerializationError>>()?;
        Self::from_wire_sections(sections).map_err(|_| SerializationError::LengthOverflow)
    }
}

impl EditorState {
    /// Encode `doc` as one JSON string with LF for stored breaks. Selection
    /// offsets count each stored break as one unit. Use [`Text::to_json`] to
    /// distinguish stored breaks from raw CR or LF within a line.
    pub fn to_json(&self) -> String {
        self.to_json_with_line_separator(&[])
    }

    /// Encode with `separator` between stored lines. An empty separator uses
    /// LF. Raw CR and LF within a line stay unchanged. The `doc` string does
    /// not distinguish a stored break from matching line content; use
    /// [`Text::to_json`] to preserve that distinction.
    pub fn to_json_with_line_separator(&self, separator: &[u16]) -> String {
        let separator = if separator.is_empty() {
            &[LF]
        } else {
            separator
        };
        let mut out = String::from("{\"doc\":");
        let lines = self.text().to_lines();
        let units = lines.iter().enumerate().flat_map(|(index, line)| {
            let prefix = if index == 0 { &[] } else { separator };
            prefix.iter().chain(line).copied()
        });
        write_string(&mut out, units);
        out.push_str(",\"selection\":{\"ranges\":[");
        for (index, range) in self.selection().ranges().iter().enumerate() {
            if index != 0 {
                out.push(',');
            }
            write!(
                out,
                "{{\"anchor\":{},\"head\":{}}}",
                range.anchor(),
                range.head()
            )
            .unwrap();
        }
        write!(out, "],\"main\":{}}}}}", self.selection().main_index()).unwrap();
        out
    }

    /// Restore with the default line breaks: CRLF, CR, and LF. Validate all
    /// selection positions after parsing the document, then keep only the
    /// designated main range. Ignore extra properties.
    pub fn from_json(json: &str) -> Result<Self, SerializationError> {
        Self::from_json_with_line_separator(json, &[])
    }

    /// Restore with an exact, non-overlapping unit sequence as the line
    /// separator. An empty separator uses the default line-break rules.
    pub fn from_json_with_line_separator(
        json: &str,
        separator: &[u16],
    ) -> Result<Self, SerializationError> {
        let [Some(doc), Some(selection)] = fields(raw(json, STATE)?, ["doc", "selection"], STATE)?
        else {
            return Err(STATE);
        };
        let text = split_lines(&read_string(doc, STATE)?, separator)?;
        let selection = read_selection(selection, text.len())?;
        Ok(Self::new(text, selection)?)
    }
}

fn raw(json: &str, invalid: SerializationError) -> Result<&RawValue, SerializationError> {
    serde_json::from_str(json).map_err(|_| invalid)
}

fn array(
    value: &RawValue,
    invalid: SerializationError,
) -> Result<Vec<&RawValue>, SerializationError> {
    if !value.get().starts_with('[') {
        return Err(invalid);
    }
    serde_json::from_str(value.get()).map_err(|_| invalid)
}

// RawValue handles value framing. Read keys as raw tokens too: deserializing
// into a map of Rust strings would reject isolated surrogates in ignored keys.
fn fields<'a, const N: usize>(
    value: &'a RawValue,
    names: [&str; N],
    invalid: SerializationError,
) -> Result<[Option<&'a RawValue>; N], SerializationError> {
    let mut rest = value
        .get()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .ok_or(invalid)?;
    let mut result = [None; N];
    while !trim_ws(rest).is_empty() {
        let key = read_string(take_raw(&mut rest, invalid)?, invalid)?;
        rest = trim_ws(rest).strip_prefix(':').ok_or(invalid)?;
        let value = take_raw(&mut rest, invalid)?;
        for (slot, name) in result.iter_mut().zip(names) {
            if key.iter().copied().eq(name.encode_utf16()) {
                // Match JSON.parse: the last use of a key wins.
                *slot = Some(value);
                break;
            }
        }
        rest = trim_ws(rest);
        if rest.is_empty() {
            break;
        }
        rest = rest.strip_prefix(',').ok_or(invalid)?;
    }
    Ok(result)
}

fn take_raw<'a>(
    rest: &mut &'a str,
    invalid: SerializationError,
) -> Result<&'a RawValue, SerializationError> {
    let mut stream = serde_json::Deserializer::from_str(rest).into_iter::<&RawValue>();
    let value = stream.next().ok_or(invalid)?.map_err(|_| invalid)?;
    *rest = &rest[stream.byte_offset()..];
    Ok(value)
}

fn trim_ws(json: &str) -> &str {
    json.trim_start_matches([' ', '\t', '\r', '\n'])
}

fn count(value: &RawValue, invalid: SerializationError) -> Result<usize, SerializationError> {
    let token = value.get();
    if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid);
    }
    token
        .parse()
        .map_err(|_| SerializationError::LengthOverflow)
}

fn read_lines(
    lines: &[&RawValue],
    invalid: SerializationError,
) -> Result<Text, SerializationError> {
    if lines.is_empty() {
        return Ok(Text::default());
    }
    let units = lines
        .iter()
        .map(|line| read_string(line, invalid))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Text::from_lines(
        &units.iter().map(Vec::as_slice).collect::<Vec<_>>(),
    )?)
}

fn split_lines(source: &[u16], separator: &[u16]) -> Result<Text, EditError> {
    let mut lines = Vec::new();
    let mut start = 0;
    if separator.is_empty() {
        for (at, &unit) in source.iter().enumerate() {
            if at >= start && matches!(unit, LF | CR) {
                lines.push(&source[start..at]);
                let crlf = unit == CR && source.get(at + 1) == Some(&LF);
                start = at + 1 + usize::from(crlf);
            }
        }
    } else {
        for (at, window) in source.windows(separator.len()).enumerate() {
            if at >= start && window == separator {
                lines.push(&source[start..at]);
                start = at + separator.len();
            }
        }
    }
    lines.push(&source[start..]);
    Text::from_lines(&lines)
}

fn read_selection(value: &RawValue, length: usize) -> Result<EditorSelection, SerializationError> {
    let [Some(ranges), Some(main)] = fields(value, ["ranges", "main"], SELECTION)? else {
        return Err(SELECTION);
    };
    let ranges = array(ranges, SELECTION)?;
    let main = count(main, SELECTION)?;
    if main >= ranges.len() {
        return Err(SELECTION);
    }
    let mut selection = EditorSelection::single(0, 0);
    for (index, range) in ranges.into_iter().enumerate() {
        let [Some(anchor), Some(head)] = fields(range, ["anchor", "head"], SELECTION)? else {
            return Err(SELECTION);
        };
        let anchor = count(anchor, SELECTION)?;
        let head = count(head, SELECTION)?;
        if anchor.max(head) > length {
            return Err(EditError::InvalidSelection.into());
        }
        if index == main {
            selection = EditorSelection::single(anchor, head);
        }
    }
    Ok(selection)
}

fn read_string(
    value: &RawValue,
    invalid: SerializationError,
) -> Result<Vec<u16>, SerializationError> {
    let mut chars = value
        .get()
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or(invalid)?
        .chars();
    let mut units = Vec::new();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            units.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
            continue;
        }
        units.push(match chars.next() {
            Some('u') => {
                let (hex, rest) = chars.as_str().split_at_checked(4).ok_or(invalid)?;
                chars = rest.chars();
                u16::from_str_radix(hex, 16).map_err(|_| invalid)?
            }
            Some(ch @ ('"' | '\\' | '/')) => ch as u16,
            Some('b') => 8,
            Some('t') => 9,
            Some('n') => LF,
            Some('f') => 12,
            Some('r') => CR,
            _ => return Err(invalid),
        });
    }
    Ok(units)
}

fn write_string(out: &mut String, units: impl IntoIterator<Item = u16>) {
    out.push('"');
    for decoded in char::decode_utf16(units) {
        match decoded {
            Ok('"') => out.push_str("\\\""),
            Ok('\\') => out.push_str("\\\\"),
            Ok('\x08') => out.push_str("\\b"),
            Ok('\t') => out.push_str("\\t"),
            Ok('\n') => out.push_str("\\n"),
            Ok('\x0c') => out.push_str("\\f"),
            Ok('\r') => out.push_str("\\r"),
            Ok(ch @ '\0'..='\x1f') => write!(out, "\\u{:04x}", ch as u16).unwrap(),
            Ok(ch) => out.push(ch),
            Err(error) => write!(out, "\\u{:04x}", error.unpaired_surrogate()).unwrap(),
        }
    }
    out.push('"');
}
