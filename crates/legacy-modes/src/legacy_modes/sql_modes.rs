//! SQL streams from `@codemirror/legacy-modes` 6.5.5.
//! Aligned delimiter indentation uses tab-expanded UTF-16 columns. Token ranges remain UTF-8 bytes.
//! See `docs/licenses/codemirror-legacy-modes.txt` for the upstream MIT notice.

use std::{borrow::Cow, collections::HashSet, sync::Arc};

use super::LegacyMode;
use crate::{
    CommentTokens,
    language::{LanguageData, StreamLanguage},
    stream_parser::{StreamParser, StringStream},
};

mod scanner;
mod specs;

use scanner::Scanner;

/// Optional syntax supported by the legacy SQL factory.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LegacySqlSupport {
    pub odbc_dot_table: bool,
    pub decimalless_float: bool,
    pub zeroless_float: bool,
    pub binary_number: bool,
    pub hex_number: bool,
    pub double_quote: bool,
    pub n_char_cast: bool,
    pub charset_cast: bool,
    pub escape_constant: bool,
    pub comment_hash: bool,
    pub comment_slash_slash: bool,
    pub comment_space_required: bool,
}

/// Result of a leading-character hook. A hook receives the stream after the
/// leading character and can consume more input, including when it falls through.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LegacySqlHookResult {
    Continue,
    Unstyled,
    Style(&'static str),
}

/// A native hook for the base scanner. It cannot replace the scanner state.
pub type LegacySqlHook = fn(&mut StringStream<'_>) -> LegacySqlHookResult;

/// Leading-character hook with access to the live SQL state.
pub type LegacySqlStateHook = fn(&mut StringStream<'_>, &mut LegacySqlState) -> LegacySqlHookResult;
/// Replaces the base scanner, including its whitespace handling, until cleared.
pub type LegacySqlTokenizer =
    fn(&mut StringStream<'_>, &mut LegacySqlState) -> Option<&'static str>;

/// Native options for [`sql`]. Word tables are space-separated and are matched
/// against the lowercased input. An empty table disables that word class.
/// Character tables specify literal characters. Use [`LegacySql::with_patterns`]
/// for ECMAScript regular expressions. The first hook for a character is used.
#[derive(Clone, Debug)]
pub struct LegacySqlConfig {
    pub client: Cow<'static, str>,
    pub atoms: Cow<'static, str>,
    pub builtin: Cow<'static, str>,
    pub keywords: Cow<'static, str>,
    pub operator_chars: Cow<'static, str>,
    pub support: LegacySqlSupport,
    pub hooks: Vec<(char, LegacySqlHook)>,
    pub date_sql: Cow<'static, str>,
    pub backslash_string_escapes: bool,
    pub brackets: Cow<'static, str>,
    pub punctuation: Cow<'static, str>,
}

impl Default for LegacySqlConfig {
    fn default() -> Self {
        Self {
            client: "".into(),
            atoms: "false true null".into(),
            builtin: specs::DEFAULT_BUILTIN.into(),
            keywords: specs::DEFAULT_KEYWORDS.into(),
            operator_chars: "*+-%<>!=&|~^/".into(),
            support: LegacySqlSupport::default(),
            hooks: Vec::new(),
            date_sql: "date time timestamp".into(),
            backslash_string_escapes: true,
            brackets: "{}()[]".into(),
            punctuation: ";.,:".into(),
        }
    }
}

/// Build a configurable legacy SQL stream parser. This is separate from the
/// modern `@codemirror/lang-sql` parser.
pub fn sql(config: LegacySqlConfig) -> LegacySql {
    LegacySql(Arc::new(Spec {
        client: words(config.client),
        atoms: words(config.atoms),
        builtin: words(config.builtin),
        keywords: words(config.keywords),
        operator_chars: CharacterTest::List(config.operator_chars),
        support: config.support,
        hooks: config.hooks,
        state_hooks: Vec::new(),
        date_sql: words(config.date_sql),
        backslash_string_escapes: config.backslash_string_escapes,
        brackets: CharacterTest::List(config.brackets),
        punctuation: CharacterTest::List(config.punctuation),
    }))
}

type Words = HashSet<Cow<'static, str>>;

fn words(list: Cow<'static, str>) -> Words {
    match list {
        Cow::Borrowed(list) => list
            .split(' ')
            .filter(|s| !s.is_empty())
            .map(Cow::Borrowed)
            .collect(),
        Cow::Owned(list) => list
            .split(' ')
            .filter(|s| !s.is_empty())
            .map(|s| Cow::Owned(s.to_owned()))
            .collect(),
    }
}

/// One shared RegExp object. Global and sticky expressions retain last_index
/// between tests, across tokens, and across parsers that receive the same object.
pub type LegacySqlPattern = super::LegacyPattern;

#[derive(Clone, Debug)]
enum CharacterTest {
    List(Cow<'static, str>),
    Pattern(LegacySqlPattern),
}

impl CharacterTest {
    fn test(&self, ch: char, encoded: bool) -> bool {
        match self {
            Self::List(chars) => chars.contains(ch),
            Self::Pattern(regex) => {
                let unit = if encoded {
                    super::unit_document::line::decode(ch)
                } else {
                    u16::try_from(ch as u32).expect("supplementary input uses the unit scanner")
                };
                regex.lock().unwrap().test(&[unit])
            }
        }
    }
}

#[derive(Clone, Debug)]
struct Spec {
    client: Words,
    atoms: Words,
    builtin: Words,
    keywords: Words,
    operator_chars: CharacterTest,
    support: LegacySqlSupport,
    hooks: Vec<(char, LegacySqlHook)>,
    state_hooks: Vec<(char, LegacySqlStateHook)>,
    date_sql: Words,
    backslash_string_escapes: bool,
    brackets: CharacterTest,
    punctuation: CharacterTest,
}

/// The native configurable legacy SQL parser.
#[derive(Clone, Debug)]
pub struct LegacySql(Arc<Spec>);

impl LegacySql {
    /// Override the operator, bracket, and punctuation tests. None keeps the
    /// current test. Each expression sees one original UTF-16 unit per call.
    pub fn with_patterns(
        mut self,
        operator: Option<LegacySqlPattern>,
        brackets: Option<LegacySqlPattern>,
        punctuation: Option<LegacySqlPattern>,
    ) -> Self {
        let spec = Arc::make_mut(&mut self.0);
        for (slot, regex) in [
            (&mut spec.operator_chars, operator),
            (&mut spec.brackets, brackets),
            (&mut spec.punctuation, punctuation),
        ] {
            if let Some(regex) = regex {
                *slot = CharacterTest::Pattern(regex);
            }
        }
        self
    }

    /// Replace the character hook table. Each hook runs just after its character.
    pub fn with_state_hooks(mut self, hooks: Vec<(char, LegacySqlStateHook)>) -> Self {
        let spec = Arc::make_mut(&mut self.0);
        spec.hooks.clear();
        spec.state_hooks = hooks;
        self
    }

    /// Get a stream language with this parser's comment and bracket data.
    pub fn language(&self) -> StreamLanguage<Self> {
        StreamLanguage::new(self.clone()).with_language_data(self.0.data())
    }
}

impl Spec {
    fn data(&self) -> LanguageData {
        let line = if self.support.comment_slash_slash {
            "//"
        } else if self.support.comment_hash {
            "#"
        } else {
            "--"
        };
        LanguageData::default()
            .with(
                "commentTokens",
                CommentTokens {
                    line: Some(line),
                    block: Some(("/*", "*/")),
                },
            )
            .with("closeBrackets", &["(", "[", "{", "'", "\"", "`"][..])
    }
}

/// A checkpoint in a legacy SQL stream.
#[derive(Clone, Debug, Default)]
pub struct LegacySqlState {
    blocked: bool,
    scanner: Scanner,
    contexts: Vec<LegacySqlContext>,
    /// `state.indent`, assigned when a delimiter context is popped.
    pub indent: Option<usize>,
    pub user_data: serde_json::Value,
}

#[derive(Clone, Copy, Debug)]
pub struct LegacySqlContext {
    pub closing: &'static str,
    pub indent: usize,
    pub column: usize,
    pub align: Option<bool>,
}

impl LegacySqlState {
    /// Root first; the last element is `state.context`.
    pub fn contexts(&self) -> &[LegacySqlContext] {
        &self.contexts
    }

    /// Install a continuation or restore the base scanner.
    pub fn set_tokenizer(&mut self, next: Option<LegacySqlTokenizer>) {
        self.scanner = next.map_or(Scanner::Base, Scanner::Custom);
    }

    fn token(&mut self, spec: &Spec, stream: &mut StringStream<'_>) -> Option<&'static str> {
        if stream.sol()
            && let Some(context) = self.contexts.last_mut()
        {
            context.align.get_or_insert(false);
        }
        let style = if let Scanner::Custom(tokenizer) = self.scanner {
            tokenizer(stream, self)
        } else if self.scanner.is_base() {
            if stream.eat_space() {
                return None;
            }
            let ch = stream.next()?;
            let result =
                if let Some((_, hook)) = spec.state_hooks.iter().find(|(key, _)| *key == ch) {
                    hook(stream, self)
                } else if let Some((_, hook)) = spec.hooks.iter().find(|(key, _)| *key == ch) {
                    hook(stream)
                } else {
                    LegacySqlHookResult::Continue
                };
            match result {
                LegacySqlHookResult::Continue => self.scanner.base(spec, stream, ch),
                LegacySqlHookResult::Style(s) => Some(s),
                LegacySqlHookResult::Unstyled => None,
            }
        } else {
            self.scanner.continuation(stream)
        };
        if style == Some("comment") {
            return style;
        }
        if let Some(context) = self.contexts.last_mut() {
            context.align.get_or_insert(true);
        }
        if let Some(closing) = match stream.current() {
            "(" => Some(")"),
            "[" => Some("]"),
            _ => None,
        } {
            self.contexts.push(LegacySqlContext {
                closing,
                indent: stream.indentation(),
                column: stream.column_utf16(),
                align: None,
            });
        } else if self
            .contexts
            .last()
            .is_some_and(|context| stream.current() == context.closing)
        {
            self.indent = self.contexts.pop().map(|c| c.indent);
        }
        style
    }

    fn indent(&self, text_after: &str, indent_unit: usize) -> Option<usize> {
        let context = self.contexts.last()?;
        let closing = text_after.starts_with(context.closing);
        if context.align == Some(true) {
            Some(context.column.saturating_add(usize::from(!closing)))
        } else {
            Some(
                context
                    .indent
                    .saturating_add(if closing { 0 } else { indent_unit }),
            )
        }
    }
}

impl StreamParser for LegacySql {
    type State = LegacySqlState;

    fn name(&self) -> Option<&str> {
        Some("sql")
    }

    fn start_state(&self, _indent_unit: usize) -> Self::State {
        LegacySqlState::default()
    }

    fn token(
        &self,
        stream: &mut StringStream<'_>,
        state: &mut Self::State,
    ) -> Option<Cow<'_, str>> {
        if state.blocked {
            return None;
        }
        if !stream.has_unit_scalars()
            && !stream.line().is_ascii()
            && [
                &self.0.operator_chars,
                &self.0.brackets,
                &self.0.punctuation,
            ]
            .iter()
            .any(|p| matches!(p, CharacterTest::Pattern(_)))
        {
            let projected =
                super::unit_input::projected_byte_token(stream, |s| state.token(&self.0, s));
            if projected.is_none() {
                state.blocked = true;
            }
            return projected.flatten().map(Cow::Borrowed);
        }
        state.token(&self.0, stream).map(Cow::Borrowed)
    }

    fn indent(&self, state: &Self::State, text_after: &str, indent_unit: usize) -> Option<usize> {
        state.indent(text_after, indent_unit)
    }
}

pub(super) fn name(_mode: LegacyMode) -> Option<&'static str> {
    Some("sql")
}

pub(super) fn data(mode: LegacyMode) -> LanguageData {
    specs::parser(mode).0.data()
}

#[derive(Clone, Debug)]
pub(super) struct State {
    mode: LegacyMode,
    inner: LegacySqlState,
}

impl State {
    pub(super) fn new(mode: LegacyMode) -> Self {
        Self {
            mode,
            inner: LegacySqlState::default(),
        }
    }

    pub(super) fn mode(&self) -> LegacyMode {
        self.mode
    }

    pub(super) fn token(&mut self, stream: &mut StringStream<'_>) -> Option<&'static str> {
        self.inner.token(&specs::parser(self.mode).0, stream)
    }

    pub(super) fn indent(&self, text_after: &str, indent_unit: usize) -> Option<usize> {
        self.inner.indent(text_after, indent_unit)
    }
}
