use std::{borrow::Cow, sync::Arc};

use regex::Regex;

use super::{LegacyMode, data, python};
use crate::legacy_modes::{LegacyPythonPatterns, unit_input::projected_byte_token};
use crate::{
    language::StreamLanguage,
    stream_parser::{StreamParser, StringStream},
};

/// Native options for [`mk_python`]. The default uses Python 3 syntax.
///
/// The lexical overrides use Rust [`Regex`] on scalar text. A suffix containing
/// a lone surrogate has no scalar string for a lexical override.
/// Use [`LegacyPython::with_patterns`] for ECMAScript overrides on original units.
/// Extra keywords and builtins are ECMAScript regexp fragments. The factory
/// joins them with the stock words, in order, before adding a word boundary.
#[derive(Clone, Debug, Default)]
pub struct LegacyPythonConfig {
    /// Versions 1 and 2 select the Python 2 rules. `None`, zero, and versions
    /// 3 and later select the Python 3 rules.
    pub version: Option<u32>,
    /// Replace the default identifier pattern, including decorator lookahead.
    pub identifiers: Option<Regex>,
    /// Add words to the keyword table.
    pub extra_keywords: Vec<String>,
    /// Add words to the built-in name table.
    pub extra_builtins: Vec<String>,
    /// Replace the standard operator pattern. The four historical patterns
    /// below are tried first, in field order, and produce operator tokens.
    pub operators: Option<Regex>,
    pub single_operators: Option<Regex>,
    pub double_operators: Option<Regex>,
    pub double_delimiters: Option<Regex>,
    pub triple_delimiters: Option<Regex>,
    /// Replace the standard punctuation pattern.
    pub delimiters: Option<Regex>,
    /// A fallback for `delimiters`, used only if it is not set.
    pub single_delimiters: Option<Regex>,
    /// Set bracket indentation. `None` and zero use the current indent unit.
    pub hanging_indent: Option<usize>,
    /// Mark an unterminated single-line string as an error and keep its string
    /// state on the next line, as the upstream factory does.
    pub single_line_string_errors: bool,
}

impl LegacyPythonConfig {
    pub(super) fn python3(&self) -> bool {
        !matches!(self.version, Some(1 | 2))
    }

    pub(super) fn hanging_indent(&self, unit: usize) -> usize {
        self.hanging_indent
            .filter(|&width| width > 0)
            .unwrap_or(unit)
    }
}

/// Build a legacy Python stream parser from `@codemirror/legacy-modes/mode/python`.
/// This is separate from the modern Python parser and from the concrete legacy
/// mode lookup. Tokens use UTF-8 byte ranges. Aligned bracket indentation
/// counts UTF-16 code units and expands tabs as upstream does. Use
/// `indent_signed` to read an unmatched root dedent. An invalid word regexp
/// panics at construction; use [`try_mk_python`] for untrusted configurations.
pub fn mk_python(config: LegacyPythonConfig) -> LegacyPython {
    try_mk_python(config).expect("invalid Python word regexp")
}

/// Fallible form of [`mk_python`] for caller-supplied regexp fragments.
pub fn try_mk_python(
    config: LegacyPythonConfig,
) -> Result<LegacyPython, codemirror_stream_parser::utf16::RegExpError> {
    Ok(LegacyPython(Arc::new(python::Config::new(config)?)))
}

/// A configurable legacy Python stream parser.
#[derive(Clone, Debug)]
pub struct LegacyPython(Arc<python::Config>);

impl LegacyPython {
    /// Replace the ECMAScript overrides. These take precedence over native regexes.
    pub fn with_patterns(mut self, patterns: LegacyPythonPatterns) -> Self {
        Arc::make_mut(&mut self.0).patterns = Some(patterns);
        self
    }

    /// Get a stream language with the default Python metadata. Custom word
    /// tables affect tokenization, not the language's autocomplete list.
    pub fn language(&self) -> StreamLanguage<Self> {
        StreamLanguage::new(self.clone()).with_language_data(data(LegacyMode::Python))
    }
}

/// A checkpoint in a configurable legacy Python stream.
#[derive(Clone, Debug)]
pub struct LegacyPythonState {
    lexer: python::State,
    blocked: bool,
}

impl StreamParser for LegacyPython {
    type State = LegacyPythonState;

    fn name(&self) -> Option<&str> {
        Some("python")
    }

    fn start_state(&self, _indent_unit: usize) -> Self::State {
        LegacyPythonState {
            lexer: python::State::new(LegacyMode::Python),
            blocked: false,
        }
    }

    fn token(
        &self,
        stream: &mut StringStream<'_>,
        state: &mut Self::State,
    ) -> Option<Cow<'_, str>> {
        if state.blocked {
            return None;
        }
        let step =
            |s: &mut StringStream<'_>| state.lexer.token_with_config(s, &self.0).map(Cow::Borrowed);
        if self.0.patterns.is_some() && !stream.has_unit_scalars() {
            return projected_byte_token(stream, step).unwrap_or_else(|| {
                state.blocked = true;
                None
            });
        }
        state
            .lexer
            .token_with_config(stream, &self.0)
            .map(Cow::Borrowed)
    }

    fn indent(&self, state: &Self::State, text_after: &str, indent_unit: usize) -> Option<usize> {
        self.indent_signed(state, text_after, indent_unit)
            .map(|n| n.clamp(0, usize::MAX as i128) as usize)
    }

    fn indent_signed(
        &self,
        state: &Self::State,
        text_after: &str,
        indent_unit: usize,
    ) -> Option<i128> {
        state
            .lexer
            .indent(text_after, self.0.hanging_indent(indent_unit))
    }
}
