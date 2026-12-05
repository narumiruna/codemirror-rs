use crate::{
    EditError,
    lint::{Diagnostic, Severity},
    utf16::Text,
};

use super::{
    JsonUnitDiagnostic,
    lexer::{Issue, IssueKind, byte_at, literal, number, skip_space, string},
};

pub(super) fn diagnostic(source: &str) -> Option<Diagnostic> {
    let failure = validate(source.as_bytes()).err()?;
    let (byte, message) = match failure.locate(|at| source[at..].encode_utf16().next()) {
        Ok((byte, message)) => (
            byte,
            located_message(source[..byte].encode_utf16(), message),
        ),
        Err(byte) => (
            0,
            String::from_utf16_lossy(&unexpected_message(
                source.encode_utf16(),
                source[..byte].encode_utf16().count(),
            )),
        ),
    };
    Some(Diagnostic::new(byte..byte, Severity::Error, message))
}

pub(super) fn unit_diagnostic(text: &Text) -> Result<Option<JsonUnitDiagnostic>, EditError> {
    unit_diagnostic_with_lines(&text.to_units(), |number| {
        text.line(number)
            .map(|line| line.range.start)
            .ok_or(EditError::InvalidRange)
    })
}

pub(super) fn unit_diagnostic_with_lines(
    source: &[u16],
    line_start: impl FnOnce(usize) -> Result<usize, EditError>,
) -> Result<Option<JsonUnitDiagnostic>, EditError> {
    let Err(failure) = validate(source) else {
        return Ok(None);
    };
    let message = match failure.locate(|at| source.get(at).copied()) {
        Ok((unit, message)) => located_message(source[..unit].iter().copied(), message)
            .encode_utf16()
            .collect(),
        Err(unit) => unexpected_message(source.iter().copied(), unit),
    };
    let position = error_position(&message, source.len(), line_start)?;
    Ok(Some(JsonUnitDiagnostic { position, message }))
}

#[derive(Clone, Copy)]
enum Expect {
    Value,
    End,
    ArrayStart,
    ArraySeparator,
    ObjectStart,
    ObjectKey,
    ObjectColon,
    ObjectSeparator,
}

enum Failure {
    Located(usize, &'static str),
    Unexpected(usize),
    Lexical(Issue),
}

// Stop at the first error. The pending expectations use space proportional
// to nesting depth, without recursion or a syntax tree.
fn validate<T: Copy + Into<u16>>(input: &[T]) -> Result<(), Failure> {
    use Expect::*;
    use Failure::*;

    let mut pending = vec![End, Value];
    let mut at = 0;
    while let Some(expect) = pending.pop() {
        at = skip_space(input, at);
        at = match (expect, byte_at(input, at)) {
            (Value, Some(b'[')) => {
                pending.push(ArrayStart);
                at + 1
            }
            (Value, Some(b'{')) => {
                pending.push(ObjectStart);
                at + 1
            }
            (Value, Some(b't' | b'f' | b'n')) => literal(input, at).map_err(Lexical)?.0,
            (Value, Some(b'-' | b'0'..=b'9')) => {
                let (end, issue) = number(input, at);
                if let Some(issue) = issue {
                    return Err(Lexical(issue));
                }
                // The number scanner stops at a second digit after a leading zero.
                if matches!(byte_at(input, end), Some(b'0'..=b'9')) {
                    return Err(Located(end, "Unexpected number in JSON"));
                }
                end
            }
            (Value | ObjectStart | ObjectKey, Some(b'"')) => {
                if !matches!(expect, Value) {
                    pending.extend([ObjectSeparator, Value, ObjectColon]);
                }
                string(input, at + 1).map_err(Lexical)?
            }
            (ArrayStart | ArraySeparator, Some(b']'))
            | (ObjectStart | ObjectSeparator, Some(b'}'))
            | (ObjectColon, Some(b':')) => at + 1,
            (ArrayStart, _) => {
                pending.extend([ArraySeparator, Value]);
                at
            }
            (ArraySeparator, Some(b',')) => {
                pending.extend([ArraySeparator, Value]);
                at + 1
            }
            (ObjectSeparator, Some(b',')) => {
                pending.push(ObjectKey);
                at + 1
            }
            (End, None) => return Ok(()),
            (Value, _) => return Err(Unexpected(at)),
            (expect, _) => {
                let message = match expect {
                    End => "Unexpected non-whitespace character after JSON",
                    ArraySeparator => "Expected ',' or ']' after array element in JSON",
                    ObjectStart => "Expected property name or '}' in JSON",
                    ObjectKey => "Expected double-quoted property name in JSON",
                    ObjectColon => "Expected ':' after property name in JSON",
                    ObjectSeparator => "Expected ',' or '}' after property value in JSON",
                    Value | ArrayStart => unreachable!("handled above"),
                };
                return Err(Located(at, message));
            }
        };
    }
    unreachable!("validation ends at End or at the first error")
}

impl Failure {
    fn locate(
        self,
        unit_at: impl FnOnce(usize) -> Option<u16>,
    ) -> Result<(usize, &'static str), usize> {
        let (at, kind) = match self {
            Self::Located(at, message) => return Ok((at, message)),
            Self::Unexpected(at) => (at, IssueKind::Literal),
            Self::Lexical(Issue { at, kind }) => (at, kind),
        };
        let message = match kind {
            IssueKind::Literal => match unit_at(at) {
                Some(0x2d | 0x30..=0x39) => "Unexpected number in JSON",
                Some(0x22) => "Unexpected string in JSON",
                _ => return Err(at),
            },
            // V8 reports EOF and non-Latin-1 escapes as unexpected tokens.
            IssueKind::Escape if !matches!(unit_at(at), Some(0..=0xff)) => return Err(at),
            IssueKind::Escape => "Bad escaped character in JSON",
            IssueKind::UnicodeEscape => "Bad Unicode escape in JSON",
            IssueKind::ControlCharacter => "Bad control character in string literal in JSON",
            IssueKind::UnterminatedString => "Unterminated string in JSON",
            IssueKind::MissingInteger => "No number after minus sign in JSON",
            IssueKind::MissingFraction => "Unterminated fractional number in JSON",
            IssueKind::MissingExponent => "Exponent part is missing a number in JSON",
        };
        Ok((at, message))
    }
}

// V8 prints a UTF-16 index and a one-based line and UTF-16 column.
fn located_message(prefix: impl Iterator<Item = u16>, message: &str) -> String {
    let (mut position, mut line, mut line_start) = (0, 1, 0);
    let mut follows_cr = false;
    for unit in prefix {
        position += 1;
        if matches!(unit, 0x0d | 0x0a) {
            line += usize::from(unit == 0x0d || !follows_cr);
            line_start = position;
        }
        follows_cr = unit == 0x0d;
    }
    let column = position - line_start + 1;
    format!("{message} at position {position} (line {line} column {column})")
}

fn unexpected_message(source: impl Iterator<Item = u16> + Clone, position: usize) -> Vec<u16> {
    let Some(unit) = source.clone().nth(position) else {
        return "Unexpected end of JSON input".encode_utf16().collect();
    };
    if ["undefined", "NaN", "Infinity", "[object Object]"]
        .into_iter()
        .any(|word| source.clone().eq(word.encode_utf16()))
    {
        return [0x22]
            .into_iter()
            .chain(source)
            .chain("\" is not valid JSON".encode_utf16())
            .collect();
    }
    // A token and either edge of a V8 excerpt can split a surrogate pair.
    const CONTEXT: usize = 10;
    let length = source.clone().count();
    let (start, end, left, right) = if length <= 2 * CONTEXT {
        (0, length, "", "")
    } else {
        let end = (position + CONTEXT).min(length);
        (
            position.saturating_sub(CONTEXT),
            end,
            if position >= CONTEXT { "..." } else { "" },
            if end < length { "..." } else { "" },
        )
    };
    let mut message: Vec<_> = "Unexpected token '".encode_utf16().collect();
    message.push(unit);
    message.extend("', ".encode_utf16());
    message.extend(left.encode_utf16());
    message.push(0x22);
    message.extend(source.skip(start).take(end - start));
    message.push(0x22);
    message.extend(right.encode_utf16());
    message.extend(" is not valid JSON".encode_utf16());
    message
}

fn error_position(
    message: &[u16],
    len: usize,
    line_start: impl FnOnce(usize) -> Result<usize, EditError>,
) -> Result<isize, EditError> {
    let suffixes = || (0..message.len()).map(|from| &message[from..]);
    if let Some((position, _)) =
        suffixes().find_map(|suffix| digits(strip_ascii(suffix, b"at position ")?))
    {
        return Ok(position.min(len) as isize);
    }
    if let Some((line, column)) = suffixes().find_map(|suffix| {
        let (line, rest) = digits(strip_ascii(suffix, b"at line ")?)?;
        let (column, _) = digits(strip_ascii(rest, b" column ")?)?;
        Some((line, column))
    }) {
        let start = line_start(line)?;
        return Ok(if column == 0 {
            start as isize - 1
        } else {
            start.saturating_add(column - 1).min(len) as isize
        });
    }
    Ok(0)
}

fn strip_ascii<'a>(input: &'a [u16], ascii: &[u8]) -> Option<&'a [u16]> {
    let (prefix, rest) = input.split_at_checked(ascii.len())?;
    prefix
        .iter()
        .copied()
        .eq(ascii.iter().copied().map(u16::from))
        .then_some(rest)
}

fn digits(input: &[u16]) -> Option<(usize, &[u16])> {
    let mut value = 0usize;
    let mut rest = input;
    while let Some((&unit, tail)) = rest.split_first() {
        if !(0x30..=0x39).contains(&unit) {
            break;
        }
        value = value
            .saturating_mul(10)
            .saturating_add(usize::from(unit - 0x30));
        rest = tail;
    }
    (rest.len() != input.len()).then_some((value, rest))
}
