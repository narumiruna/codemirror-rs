use std::fmt;

/// The parser could not finish a parse. Offsets use the parser's input
/// coordinates: UTF-8 bytes for native text, or units for a UTF-16 parse.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SyntaxError {
    /// The lexer could not read a token, or the state has no action for it.
    UnexpectedToken {
        offset: usize,
        state: u16,
        term: Option<u16>,
    },
    /// More than one distinct action matches the lookahead in the strict parser.
    Ambiguous {
        offset: usize,
        state: u16,
        term: u16,
    },
    /// A tokenizer or specializer returned a reserved or out-of-range term.
    InvalidTokenTerm { offset: usize, term: u16 },
    /// An external token has an invalid absolute UTF-16 end offset.
    InvalidTokenEnd { offset: usize, end: usize },
    /// A selected input range is reversed, overlaps an earlier range,
    /// exceeds the input, or splits a scalar in byte input.
    InvalidInputRange { offset: usize, end: usize },
    /// The action needs a stack frame or goto that does not exist.
    InvalidTransition { offset: usize, state: u16 },
    /// The parser or tokenizer exceeded its work or progress limit.
    LimitExceeded { offset: usize },
}

impl SyntaxError {
    pub fn map_offset(mut self, map: impl FnOnce(usize) -> usize) -> Self {
        let offset = match &mut self {
            Self::UnexpectedToken { offset, .. }
            | Self::Ambiguous { offset, .. }
            | Self::InvalidTokenTerm { offset, .. }
            | Self::InvalidTokenEnd { offset, .. }
            | Self::InvalidInputRange { offset, .. }
            | Self::InvalidTransition { offset, .. }
            | Self::LimitExceeded { offset } => offset,
        };
        *offset = map(*offset);
        self
    }
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedToken {
                offset,
                state,
                term: Some(term),
            } => {
                write!(
                    f,
                    "unexpected Lezer term {term} in state {state} at offset {offset}"
                )
            }
            Self::UnexpectedToken {
                offset,
                state,
                term: None,
            } => {
                write!(f, "no Lezer token in state {state} at offset {offset}")
            }
            Self::Ambiguous {
                offset,
                state,
                term,
            } => {
                write!(
                    f,
                    "ambiguous Lezer actions for term {term} in state {state} at offset {offset}"
                )
            }
            Self::InvalidTokenTerm { offset, term } => {
                write!(f, "invalid Lezer token term {term} at offset {offset}")
            }
            Self::InvalidTokenEnd { offset, end } => {
                write!(
                    f,
                    "invalid Lezer token end at UTF-16 offset {end} for input offset {offset}"
                )
            }
            Self::InvalidInputRange { offset, end } => {
                write!(f, "invalid parse input range {offset}..{end}")
            }
            Self::InvalidTransition { offset, state } => {
                write!(
                    f,
                    "invalid Lezer transition in state {state} at offset {offset}"
                )
            }
            Self::LimitExceeded { offset } => {
                write!(f, "Lezer parse limit exceeded at offset {offset}")
            }
        }
    }
}

impl std::error::Error for SyntaxError {}
