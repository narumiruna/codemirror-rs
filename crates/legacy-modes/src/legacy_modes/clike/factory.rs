use std::{borrow::Cow, collections::HashSet, sync::Arc};

use regex::Regex;

use super::{LegacyClikeContext, LegacyClikeState, common_data, indent_trigger};
use crate::{
    language::{LanguageData, StreamLanguage},
    stream_parser::{StreamParser, StringStream},
};

/// Case-sensitive word membership for the configurable C-like parser.
#[derive(Clone, Debug)]
pub enum LegacyClikeWords {
    /// Literal keys. Autocomplete follows JS Object.keys order: array index
    /// keys first, then the other keys in insertion order, without duplicates.
    List(Vec<String>),
    /// Test a whole token. Predicates do not contribute autocomplete entries.
    Predicate(fn(&str) -> bool),
}

impl Default for LegacyClikeWords {
    fn default() -> Self {
        Self::List(Vec::new())
    }
}

impl LegacyClikeWords {
    const EMPTY: Self = Self::List(Vec::new());

    pub(super) fn contains(&self, word: &str) -> bool {
        match self {
            Self::List(words) => words.iter().any(|candidate| candidate == word),
            Self::Predicate(test) => test(word),
        }
    }

    fn complete(&self) -> impl Iterator<Item = &str> {
        let words = match self {
            Self::List(words) => words.as_slice(),
            Self::Predicate(_) => &[],
        };
        let mut seen = HashSet::new();
        let mut keys: Vec<_> = words
            .iter()
            .map(String::as_str)
            .filter(|word| seen.insert(*word))
            .collect();
        // 2^32 - 1 and strings with leading zeroes are not array indices.
        keys.sort_by_key(|s| {
            s.parse::<u32>()
                .ok()
                .filter(|n| *n != u32::MAX && n.to_string() == *s)
                .unwrap_or(u32::MAX)
        });
        keys.into_iter()
    }
}

/// Result of a character hook or a post-token hook.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LegacyClikeHookResult {
    /// Use the base scanner or keep the existing token style.
    Continue,
    /// Return a token without a style.
    Unstyled,
    /// Return the given style.
    Style(&'static str),
    /// Return a style computed from this token or saved parser state.
    Owned(String),
}

impl LegacyClikeHookResult {
    pub(super) fn style(self, fallback: Option<Cow<'static, str>>) -> Option<Cow<'static, str>> {
        match self {
            Self::Continue => fallback,
            Self::Unstyled => None,
            Self::Style(style) => Some(Cow::Borrowed(style)),
            Self::Owned(style) => Some(Cow::Owned(style)),
        }
    }
}

/// Scan a token after the leading character. Do not change the token start.
/// On `Continue`, the base scanner resumes at the hook's cursor.
/// A handled token must include the leading character.
pub type LegacyClikeHook = fn(&mut StringStream<'_>) -> LegacyClikeHookResult;

/// Change a token's style after the definition check. As upstream, this does
/// not run for whitespace or tokens already classified as `comment` or `meta`.
pub type LegacyClikeTokenHook = fn(&StringStream<'_>, Option<&str>) -> LegacyClikeHookResult;

/// State-aware counterparts of `hooks[ch]`, `hooks.token`, and `hooks.indent`.
/// The callback object belongs to the configuration. Store document-dependent
/// data in `state`, not in the callback object: edits can resume a saved line.
/// The live callback cursor reads original UTF-16 units, including lone halves.
/// Do not replace the line or change the token start.
pub trait LegacyClikeCallbacks: std::fmt::Debug + Send + Sync {
    /// Called just after the leading character. Continue at the returned cursor.
    fn character(
        &self,
        _ch: u16,
        _stream: &mut codemirror_stream_parser::utf16::StringStream<'_>,
        _state: &mut LegacyClikeState,
    ) -> LegacyClikeHookResult {
        LegacyClikeHookResult::Continue
    }

    /// Called after context and definition detection, before `styleDefs` and
    /// before updating `prev_token`. `Continue` means JS `undefined`, not null.
    fn token(
        &self,
        _stream: &mut codemirror_stream_parser::utf16::StringStream<'_>,
        _state: &mut LegacyClikeState,
        _style: Option<&str>,
    ) -> LegacyClikeHookResult {
        LegacyClikeHookResult::Continue
    }

    /// `context` is the selected indent context. It need not be the top of
    /// the state's stack. Zero and negative results are valid overrides.
    fn indent(
        &self,
        _state: &LegacyClikeState,
        _context: &LegacyClikeContext,
        _text_after: &[u16],
        _unit: usize,
    ) -> Option<i128> {
        None
    }
}

/// The context selected for an indentation query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LegacyClikeIndentKind {
    Top,
    Statement,
    /// A delimiter context, identified by its closing character.
    Delimiter(char),
}

/// Read-only indentation data. Columns count tab-expanded UTF-16 code units.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LegacyClikeIndentContext {
    pub kind: LegacyClikeIndentKind,
    /// Base indentation. At the root, this is the negative of the start state's
    /// indent unit. Values outside the `isize` range saturate.
    pub indented: isize,
    /// The column at which this context started.
    pub column: usize,
    /// `None` if no token or subsequent line has decided alignment yet.
    pub align: Option<bool>,
}

/// The native form of `hooks.indent`. It receives the selected context, the
/// text after the indent position, and the query's indent unit. Return `None`
/// to use the built-in rule, or `Some(column)` to override it, including zero.
/// The hook is not called inside a continued token or after a type at the end
/// of a line in top scope.
pub type LegacyClikeIndentHook = fn(LegacyClikeIndentContext, &str, usize) -> Option<usize>;

/// Native options for [`clike`]. Defaults match `clike({})`, not the C mode.
/// Pattern overrides use Rust [`Regex`]. Character patterns test one Unicode
/// scalar. A number pattern must match a nonempty prefix at the cursor.
#[derive(Clone, Debug)]
pub struct LegacyClikeConfig {
    /// Parser name. `None` leaves the mode unnamed.
    pub name: Option<String>,
    pub keywords: LegacyClikeWords,
    pub types: LegacyClikeWords,
    pub builtin: LegacyClikeWords,
    pub atoms: LegacyClikeWords,
    /// Words in `keywords` or `builtin` that start a statement context.
    pub block_keywords: LegacyClikeWords,
    /// Words in `keywords` that mark the next variable as a definition.
    pub def_keywords: LegacyClikeWords,
    /// Test otherwise unclassified words for the `builtin` style, before `atoms`.
    pub is_reserved_identifier: Option<fn(&str) -> bool>,
    /// ECMAScript overrides. Each supplied field takes precedence over its Rust regex.
    pub patterns: Option<Arc<crate::legacy_modes::LegacyClikePatterns>>,
    pub is_punctuation_char: Option<Regex>,
    pub number_start: Option<Regex>,
    pub number: Option<Regex>,
    pub is_operator_char: Option<Regex>,
    pub is_identifier_char: Option<Regex>,
    /// Literal joiner for a qualified identifier. An empty string is ignored.
    pub namespace_separator: Option<String>,
    /// Keep an open single- or double-quoted string across lines even without
    /// a trailing backslash.
    pub multi_line_strings: bool,
    /// Mark a function definition after a type at top scope.
    pub type_first_definitions: bool,
    /// Return `variable` in place of `def`. Default: true (keep `def`).
    pub style_defs: bool,
    /// Preferred width for statements and unaligned call arguments. Zero
    /// uses the current indent unit.
    pub statement_indent_unit: usize,
    /// Use indentation instead of column alignment for call arguments.
    pub dont_align_calls: bool,
    /// Track statement indentation, not only delimiters. Default: true.
    pub indent_statements: bool,
    /// Include `case`, `default`, and `{}` in the `indentOnInput` trigger.
    /// This does not change switch block indentation. Default: true.
    pub indent_switch: bool,
    /// Skip statement contexts whose first token matches this pattern.
    pub dont_indent_statements: Option<Regex>,
    /// Align a line that begins with `{` or `(` to the nearest brace block
    /// or to the document root.
    pub allman_indentation: bool,
    /// Leading-character hooks. The first hook for a character is used.
    pub hooks: Vec<(char, LegacyClikeHook)>,
    pub token_hook: Option<LegacyClikeTokenHook>,
    /// Full hook interface. When set, this replaces the three shorthand hooks.
    pub callbacks: Option<Arc<dyn LegacyClikeCallbacks>>,
    /// Override indentation after context selection and before built-in rules, including Allman.
    pub indent_hook: Option<LegacyClikeIndentHook>,
    /// Add or replace entries in the default language data.
    pub language_data: Option<fn(LanguageData) -> LanguageData>,
}

impl Default for LegacyClikeConfig {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl LegacyClikeConfig {
    pub(super) const DEFAULT: Self = Self {
        name: None,
        keywords: LegacyClikeWords::EMPTY,
        types: LegacyClikeWords::EMPTY,
        builtin: LegacyClikeWords::EMPTY,
        atoms: LegacyClikeWords::EMPTY,
        block_keywords: LegacyClikeWords::EMPTY,
        def_keywords: LegacyClikeWords::EMPTY,
        is_reserved_identifier: None,
        patterns: None,
        is_punctuation_char: None,
        number_start: None,
        number: None,
        is_operator_char: None,
        is_identifier_char: None,
        namespace_separator: None,
        multi_line_strings: false,
        type_first_definitions: false,
        style_defs: true,
        statement_indent_unit: 0,
        dont_align_calls: false,
        indent_statements: true,
        indent_switch: true,
        dont_indent_statements: None,
        allman_indentation: false,
        hooks: Vec::new(),
        token_hook: None,
        callbacks: None,
        indent_hook: None,
        language_data: None,
    };
}

/// Build a Rust stream parser based on `@codemirror/legacy-modes/mode/clike`.
/// This does not register a new concrete [`super::LegacyMode`].
///
/// [`LegacyClikeCallbacks`] receives the live parser state. Namespace separators
/// are literals, not patterns. Use `patterns` for ECMAScript regular expressions.
/// The byte scanner ignores empty number matches. `indent_signed` retains
/// negative results; `indent` clamps them to an editor column.
pub fn clike(config: LegacyClikeConfig) -> LegacyClike {
    LegacyClike(Arc::new(config))
}

/// A configurable legacy C-like stream parser.
#[derive(Clone, Debug)]
pub struct LegacyClike(pub(super) Arc<LegacyClikeConfig>);

impl LegacyClike {
    /// Get a stream language with the comment markers, indentation trigger,
    /// and `autocomplete` (`Vec<String>`) from the configured word lists.
    pub fn language(&self) -> StreamLanguage<Self> {
        let config = &self.0;
        let words: Vec<String> = [
            &config.keywords,
            &config.types,
            &config.builtin,
            &config.atoms,
        ]
        .into_iter()
        .flat_map(LegacyClikeWords::complete)
        .map(str::to_owned)
        .collect();
        let data = common_data()
            .with("indentOnInput", indent_trigger(config.indent_switch))
            .with("autocomplete", words);
        let data = if let Some(override_data) = config.language_data {
            override_data(data)
        } else {
            data
        };
        StreamLanguage::new(self.clone()).with_language_data(data)
    }
}

impl StreamParser for LegacyClike {
    type State = LegacyClikeState;

    fn name(&self) -> Option<&str> {
        self.0.name.as_deref()
    }

    fn start_state(&self, indent_unit: usize) -> Self::State {
        LegacyClikeState::for_mode(None, indent_unit)
    }

    fn token(
        &self,
        stream: &mut StringStream<'_>,
        state: &mut Self::State,
    ) -> Option<Cow<'_, str>> {
        if state.blocked {
            return None;
        }
        if stream.has_unit_scalars()
            || (self.0.patterns.is_none()
                && self.0.callbacks.is_none()
                && !matches!(state.scan, Some(super::Scan::Callback(_))))
        {
            return state.token_with(stream, &self.0);
        }
        self.byte_callback_token(stream, state)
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
        state.indent_with(text_after, indent_unit, &self.0)
    }
}
