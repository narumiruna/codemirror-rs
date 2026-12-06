// Port of @lezer/python 1.1.20 src/tokens.js. See docs/licenses/codemirror-lang-python.txt.
use std::sync::Arc;

use super::{
    super::lezer::{
        ContextTracker, ExternalOptions, ExternalToken, ExternalTokenizer, ParseError, StackView,
        TokenInput, Tokenizer,
    },
    tables::*,
};

const BRACKETED: u8 = 1;
const STRING_FLAG: u8 = 2;
const DOUBLE_QUOTE: u8 = 4;
const LONG: u8 = 8;
const RAW: u8 = 16;
const FORMAT: u8 = 32;

#[derive(Clone, Default)]
pub(super) struct Context(Option<Arc<Frame>>);

struct Frame {
    parent: Context,
    indent: usize,
    flags: u8,
    depth: usize,
    hash: i64,
}

impl PartialEq for Context {
    fn eq(&self, other: &Self) -> bool {
        let (mut left, mut right) = (&self.0, &other.0);
        while let (Some(a), Some(b)) = (left, right) {
            if Arc::ptr_eq(a, b) {
                return true;
            }
            if a.depth != b.depth || a.indent != b.indent || a.flags != b.flags {
                return false;
            }
            (left, right) = (&a.parent.0, &b.parent.0);
        }
        left.is_none() && right.is_none()
    }
}

impl Eq for Context {}

impl Drop for Context {
    fn drop(&mut self) {
        // A rejected parse can uniquely own a deep stack of contexts.
        while let Some(mut frame) = self.0.take().and_then(Arc::into_inner) {
            self.0 = frame.parent.0.take();
        }
    }
}

impl Context {
    fn push(&self, indent: usize, flags: u8) -> Self {
        Self(Some(Arc::new(Frame {
            parent: self.clone(),
            indent,
            flags,
            depth: self.0.as_ref().map_or(1, |parent| parent.depth + 1),
            hash: i64::from((self.hash() as i32).wrapping_shl(9))
                + indent as i64 * 17
                + i64::from(flags) * 65,
        })))
    }

    fn pop(&self) -> Option<Self> {
        self.0.as_ref().map(|frame| frame.parent.clone())
    }

    fn hash(&self) -> i64 {
        self.0.as_ref().map_or(0, |frame| frame.hash)
    }

    fn indent(&self) -> usize {
        self.0.as_ref().map_or(0, |frame| frame.indent)
    }

    fn flags(&self) -> u8 {
        self.0.as_ref().map_or(0, |frame| frame.flags)
    }
}

// Frames are immutable. Checkpoints restore the full context, and the
// indentation read during a shift is part of the recorded input extent.
pub(super) fn tracker(exact_units: bool) -> ContextTracker<Context> {
    ContextTracker::new(Context::default())
        .with_cold_hash(Context::hash)
        .with_shift(move |cx, term, stack, input| match term {
            INDENT => {
                let end = stack.byte_offset();
                let indent = if exact_units {
                    // In unit mode the stack offset is the end of the shifted
                    // span. An inserted indent has no text, even before spaces.
                    count_indent_to(input, end)?
                } else {
                    count_indent(input)?
                };
                Ok(Some(cx.push(indent, 0)))
            }
            DEDENT => Ok(cx.pop()),
            PAREN_L | BRACKET_L | BRACE_L | REPLACEMENT_START => Ok(Some(cx.push(0, BRACKETED))),
            STRING_START..=STRING_START_FRLD => {
                // The serialized terms vary quote, length, raw, then format.
                let flags = ((term - STRING_START) as u8) << 2;
                Ok(Some(
                    cx.push(0, flags | STRING_FLAG | (cx.flags() & BRACKETED)),
                ))
            }
            _ => Ok(None),
        })
        .with_reduce(|cx, term, _, _| {
            let flags = cx.flags();
            let bracketed = matches!(
                term,
                PARENTHESIZED_EXPRESSION
                    | TUPLE_EXPRESSION
                    | COMPREHENSION_EXPRESSION
                    | IMPORT_LIST
                    | ARG_LIST
                    | PARAM_LIST
                    | ARRAY_EXPRESSION
                    | ARRAY_COMPREHENSION_EXPRESSION
                    | SUBSCRIPT
                    | SET_EXPRESSION
                    | SET_COMPREHENSION_EXPRESSION
                    | FORMAT_STRING
                    | FORMAT_REPLACEMENT
                    | NESTED_FORMAT_REPLACEMENT
                    | DICTIONARY_EXPRESSION
                    | DICTIONARY_COMPREHENSION_EXPRESSION
                    | SEQUENCE_PATTERN
                    | MAPPING_PATTERN
                    | PATTERN_ARG_LIST
                    | TYPE_PARAM_LIST
            );
            Ok(
                if (flags & BRACKETED != 0 && bracketed)
                    || (flags & STRING_FLAG != 0 && matches!(term, STRING | FORMAT_STRING))
                {
                    cx.pop()
                } else {
                    None
                },
            )
        })
}

fn context<'a>(stack: &'a StackView<'_>) -> &'a Context {
    stack.context().expect("Python grammar context")
}

pub(super) fn tokenizers(exact_units: bool) -> [Tokenizer; 9] {
    [
        Tokenizer::External(ExternalTokenizer::new_deterministic(
            ExternalOptions::default(),
            |input, _| legacy_print(input),
        )),
        Tokenizer::External(ExternalTokenizer::new_deterministic(
            ExternalOptions::default(),
            indentation,
        )),
        Tokenizer::External(ExternalTokenizer::new_deterministic(
            ExternalOptions {
                // The blank-line probe depends on the LR stack, not just the context.
                contextual: true,
                ..ExternalOptions::default()
            },
            newlines,
        )),
        Tokenizer::External(ExternalTokenizer::new_deterministic(
            ExternalOptions::default(),
            move |input, stack| strings(input, stack, exact_units),
        )),
        0.into(),
        1.into(),
        2.into(),
        3.into(),
        4.into(),
    ]
}

const LF: u16 = b'\n' as u16;
const CR: u16 = b'\r' as u16;
const HASH: u16 = b'#' as u16;
const SPACE: u16 = b' ' as u16;
const TAB: u16 = b'\t' as u16;
const OPEN_PAREN: u16 = b'(' as u16;
const DOT: u16 = b'.' as u16;
const OPEN_BRACE: u16 = b'{' as u16;
const CLOSE_BRACE: u16 = b'}' as u16;
const SINGLE_QUOTE: u16 = b'\'' as u16;
const DOUBLE: u16 = b'"' as u16;
const BACKSLASH: u16 = b'\\' as u16;

fn newlines(
    input: &mut TokenInput<'_>,
    stack: &StackView<'_>,
) -> Result<Option<ExternalToken>, ParseError> {
    let Some(next) = input.peek(0)? else {
        return Ok(Some(input.token(EOF)));
    };
    if context(stack).flags() & BRACKETED != 0 {
        if matches!(next, LF | CR) {
            return line_break(input, NEWLINE_BRACKETED);
        }
    } else if matches!(input.peek(-1)?, None | Some(LF | CR))
        && stack.can_shift(BLANK_LINE_START)?
    {
        let blank = input.token(BLANK_LINE_START);
        count_indent(input)?;
        if matches!(input.peek(0)?, Some(LF | CR | HASH)) {
            return Ok(Some(blank));
        }
    } else if matches!(next, LF | CR) {
        return line_break(input, NEWLINE);
    }
    Ok(None)
}

// Lezer accepts these fixed widths without advancing. At a gap the token
// ends on the left; consuming a unit and then accepting ends on the right.
fn line_break(input: &mut TokenInput<'_>, term: u16) -> Result<Option<ExternalToken>, ParseError> {
    if input.is_ranged() {
        return input.token_at_offset(term, 1).map(Some);
    }
    input.advance(1)?;
    Ok(Some(input.token(term)))
}

fn count_indent(input: &mut TokenInput<'_>) -> Result<usize, ParseError> {
    let mut depth = 0;
    let mut next = input.peek(0)?;
    while let Some(SPACE | TAB) = next {
        depth = indent_step(depth, next);
        next = input.advance(1)?;
    }
    Ok(depth)
}

fn count_indent_to(input: &mut TokenInput<'_>, end: usize) -> Result<usize, ParseError> {
    let mut depth = 0;
    if input.position() < end {
        let mut next = input.peek(0)?;
        while input.position() < end {
            depth = indent_step(depth, next);
            next = input.advance(1)?;
        }
    }
    Ok(depth)
}

fn indent_step(depth: usize, next: Option<u16>) -> usize {
    depth + if next == Some(TAB) { 8 - depth % 8 } else { 1 }
}

fn indentation(
    input: &mut TokenInput<'_>,
    stack: &StackView<'_>,
) -> Result<Option<ExternalToken>, ParseError> {
    let cx = context(stack);
    if cx.flags() != 0 || !matches!(input.peek(-1)?, Some(LF | CR)) {
        return Ok(None);
    }
    let dedent = input.token(DEDENT);
    let depth = count_indent(input)?;
    if matches!(input.peek(0)?, Some(LF | CR | HASH)) {
        return Ok(None);
    }
    Ok(match depth.cmp(&cx.indent()) {
        std::cmp::Ordering::Less => Some(dedent),
        std::cmp::Ordering::Greater => Some(input.token(INDENT)),
        std::cmp::Ordering::Equal => None,
    })
}

fn legacy_print(input: &mut TokenInput<'_>) -> Result<Option<ExternalToken>, ParseError> {
    for ch in b"print" {
        if input.peek(0)? != Some(u16::from(*ch)) {
            return Ok(None);
        }
        input.advance(1)?;
    }
    let print = input.token(PRINT_KEYWORD);
    let mut next = input.peek(0)?;
    if next
        .and_then(|ch| u8::try_from(ch).ok())
        .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
    {
        return Ok(None);
    }
    while matches!(next, Some(SPACE | TAB)) {
        next = input.advance(1)?;
    }
    Ok((!matches!(next, Some(OPEN_PAREN | DOT | LF | CR | HASH))).then_some(print))
}

fn strings(
    input: &mut TokenInput<'_>,
    stack: &StackView<'_>,
    exact_units: bool,
) -> Result<Option<ExternalToken>, ParseError> {
    let flags = context(stack).flags();
    let quote = if flags & DOUBLE_QUOTE != 0 {
        DOUBLE
    } else {
        SINGLE_QUOTE
    };
    let long = flags & LONG != 0;
    let escapes = flags & RAW == 0;
    let format = flags & FORMAT != 0;
    let start = input.position();
    let mut next = input.peek(0)?;
    while let Some(ch) = next {
        let at_start = input.position() == start;
        if format && ch == OPEN_BRACE {
            if input.peek(1)? == Some(OPEN_BRACE) {
                next = input.advance(2)?;
            } else if at_start {
                if input.is_ranged() {
                    return input.token_at_offset(REPLACEMENT_START, 1).map(Some);
                }
                input.advance(1)?;
                return Ok(Some(input.token(REPLACEMENT_START)));
            } else {
                break;
            }
        } else if escapes && ch == BACKSLASH {
            if !at_start {
                break;
            }
            if let Some(escaped) = input.advance(1)? {
                // Byte tokens must end at scalar boundaries. Lezer's
                // exact unit escape consumes only the first surrogate half.
                let width = if !exact_units && (0xD800..=0xDBFF).contains(&escaped) {
                    2
                } else {
                    1
                };
                input.advance(width)?;
                skip_escape(input, escaped)?;
            }
            return Ok(Some(input.token(ESCAPE)));
        } else if ch == BACKSLASH && !escapes && input.peek(1)?.is_some() {
            next = input.advance(2)?;
        } else if ch == quote
            && (!long || input.peek(1)? == Some(quote) && input.peek(2)? == Some(quote))
        {
            if at_start {
                let width = if long { 3 } else { 1 };
                if input.is_ranged() {
                    return input.token_at_offset(STRING_END, width).map(Some);
                }
                input.advance(width as usize)?;
                return Ok(Some(input.token(STRING_END)));
            }
            break;
        } else if ch == LF && (exact_units || !long) {
            if long {
                // Lezer ends each long-string content token after LF.
                input.advance(1)?;
            } else if at_start {
                return Ok(Some(input.token(STRING_END)));
            }
            break;
        } else {
            next = input.advance(1)?;
        }
    }
    Ok((input.position() > start).then(|| input.token(STRING_CONTENT)))
}

fn skip_escape(input: &mut TokenInput<'_>, escaped: u16) -> Result<(), ParseError> {
    let len = match u8::try_from(escaped).ok() {
        Some(b'o' | b'x') => 2,
        Some(b'u') => 4,
        Some(b'U') => 8,
        Some(b'N') if input.peek(0)? == Some(OPEN_BRACE) => {
            let mut ch = input.advance(1)?;
            while !matches!(ch, None | Some(CLOSE_BRACE | SINGLE_QUOTE | DOUBLE | LF)) {
                ch = input.advance(1)?;
            }
            if ch == Some(CLOSE_BRACE) {
                input.advance(1)?;
            }
            return Ok(());
        }
        _ => return Ok(()),
    };
    for _ in 0..len {
        let Some(ch) = input.peek(0)?.and_then(|ch| u8::try_from(ch).ok()) else {
            break;
        };
        if if escaped == u16::from(b'o') {
            !(b'0'..=b'7').contains(&ch)
        } else {
            !ch.is_ascii_hexdigit()
        } {
            break;
        }
        input.advance(1)?;
    }
    Ok(())
}
