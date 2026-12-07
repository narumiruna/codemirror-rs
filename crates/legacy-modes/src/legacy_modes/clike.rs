//! Concrete streams and the native `clike` factory from `@codemirror/legacy-modes` 6.5.5.
//! See `docs/licenses/codemirror-legacy-modes.txt` for the MIT notice.
//!
//! These are lexical modes, not syntax parsers. Token ranges use UTF-8 bytes.
//! Delimiter alignment uses tab-expanded UTF-16 columns, as in the pinned modes.
//! Ceylon keeps pending interpolation in document state and advances when its
//! number pattern would otherwise match no characters.

use std::{
    borrow::Cow,
    sync::{Arc, LazyLock, OnceLock},
};

use regex::Regex;

use super::{LegacyMode, js_line_terminator, js_space};
use crate::{CommentTokens, language::LanguageData, stream_parser::StringStream};

mod factory;
mod scanner;
mod spec;
mod units;

use factory::LegacyClikeIndentKind as Kind;
pub use factory::{
    LegacyClike, LegacyClikeCallbacks, LegacyClikeConfig, LegacyClikeHook, LegacyClikeHookResult,
    LegacyClikeIndentContext, LegacyClikeIndentHook, LegacyClikeIndentKind, LegacyClikeTokenHook,
    LegacyClikeWords, clike,
};
use scanner::{Scan, base};
use spec::spec;

static DEFAULT_CONFIG: LegacyClikeConfig = LegacyClikeConfig::DEFAULT;

pub(super) fn name(mode: LegacyMode) -> &'static str {
    spec(mode).name
}

pub(super) fn data(mode: LegacyMode) -> LanguageData {
    static COMPLETIONS: [OnceLock<Vec<&str>>; LegacyMode::ALL.len()] =
        [const { OnceLock::new() }; LegacyMode::ALL.len()];
    let spec = spec(mode);
    let words = COMPLETIONS[mode as usize].get_or_init(|| {
        [spec.keywords, spec.types, spec.builtins, spec.atoms]
            .into_iter()
            .filter(|words| !words.is_empty())
            .flat_map(|words| words.split(' '))
            .collect()
    });
    let indent_switch = !matches!(
        mode,
        LegacyMode::Scala | LegacyMode::Shader | LegacyMode::Ceylon
    );
    let data = common_data()
        .with("indentOnInput", indent_trigger(indent_switch))
        .with("autocomplete", words.as_slice());
    if matches!(
        mode,
        LegacyMode::Scala | LegacyMode::Kotlin | LegacyMode::Ceylon
    ) {
        data.with("closeBrackets", &["(", "[", "{", "'", "\"", "\"\"\""][..])
    } else {
        data
    }
}

fn common_data() -> LanguageData {
    LanguageData::default().with(
        "commentTokens",
        CommentTokens {
            line: Some("//"),
            block: Some(("/*", "*/")),
        },
    )
}

fn indent_trigger(indent_switch: bool) -> fn(&str) -> bool {
    if indent_switch {
        |line| {
            let line = line.trim_start_matches(js_space);
            matches!(line, "{" | "{}" | "}" | "default:")
                || line
                    .strip_prefix("case ")
                    .is_some_and(|tail| tail.ends_with(':') && !tail.contains(js_line_terminator))
        }
    } else {
        |line| matches!(line.trim_start_matches(js_space), "{" | "}")
    }
}

pub(super) use LegacyClikeState as State;

/// Live C-like parser state. Stream checkpoints clone the stack, continuation,
/// previous token and caller data together. Contexts are ordered root first.
#[derive(Clone, Debug)]
pub struct LegacyClikeState {
    mode: Option<LegacyMode>,
    scan: Option<Scan>,
    // The exact unit path reports the stock error on a zero-length number.
    pub(super) retain_stalls: bool,
    blocked: bool,
    context: Vec<LegacyClikeContext>,
    pub indented: i128,
    pub start_of_line: bool,
    /// The previous style, definition marker, or unstyled punctuation.
    pub prev_token: Option<Cow<'static, str>>,
    /// The pin creates this property only on its first top-scope EOL check.
    pub type_at_end_of_line: LegacyClikeLineType,
    /// Extra state owned by the caller's hooks. Initially null.
    pub user_data: serde_json::Value,
    ceylon_string: Option<bool>,
    dart_strings: Vec<Scan>,
}

/// Value of the optional `state.typeAtEndOfLine` property. The stock
/// `typeBefore` returns true or undefined, not false.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LegacyClikeLineType {
    Missing,
    Undefined,
    Bool(bool),
}

/// A context in the parser stack. Only a statement has `info` (its first token).
#[derive(Clone, Debug)]
pub struct LegacyClikeContext {
    kind: Kind,
    /// Scalar statement spelling; absent when the spelling contains a lone unit.
    pub info: Option<Arc<str>>,
    unpaired_info: Option<Arc<[u16]>>,
    pub align: Option<bool>,
    pub column: usize,
    pub indented: i128,
}

impl LegacyClikeContext {
    /// Exact first token of the statement, even when it splits a scalar.
    pub fn info_utf16(&self) -> Option<Cow<'_, [u16]>> {
        self.info
            .as_ref()
            .map(|s| Cow::Owned(s.encode_utf16().collect()))
            .or_else(|| self.unpaired_info.as_deref().map(Cow::Borrowed))
    }
    pub fn kind(&self) -> Kind {
        self.kind
    }
}

/// A saved scanner continuation, including open stock strings and comments.
#[derive(Clone, Debug)]
pub struct LegacyClikeTokenizer(Scan);

type ContinuationFn = dyn Fn(
        &mut codemirror_stream_parser::utf16::StringStream<'_>,
        &mut LegacyClikeState,
    ) -> Option<Cow<'static, str>>
    + Send
    + Sync;

#[derive(Clone)]
struct Continuation(Arc<ContinuationFn>);

impl std::fmt::Debug for Continuation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Continuation")
    }
}

impl LegacyClikeTokenizer {
    /// The function remains active until it clears or replaces `state.tokenizer()`.
    /// Copies share the function and its captures; keep mutable line state in `state`.
    pub fn new(
        scan: impl Fn(
            &mut codemirror_stream_parser::utf16::StringStream<'_>,
            &mut LegacyClikeState,
        ) -> Option<Cow<'static, str>>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self(Scan::Callback(Continuation(Arc::new(scan))))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Punctuation {
    Char(char),
    NewStatement,
}

#[derive(Default)]
struct TokenControl {
    punc: Option<Punctuation>,
    def_keyword: bool,
    reset_align: bool,
}

impl State {
    pub(super) fn new(mode: LegacyMode, indent_unit: usize) -> Self {
        Self::for_mode(Some(mode), indent_unit)
    }

    fn for_mode(mode: Option<LegacyMode>, indent_unit: usize) -> Self {
        Self {
            mode,
            scan: None,
            retain_stalls: false,
            blocked: false,
            context: vec![LegacyClikeContext {
                kind: Kind::Top,
                info: None,
                unpaired_info: None,
                align: Some(false),
                column: 0,
                indented: -(indent_unit as i128),
            }],
            indented: 0,
            start_of_line: true,
            prev_token: None,
            type_at_end_of_line: LegacyClikeLineType::Missing,
            user_data: serde_json::Value::Null,
            ceylon_string: None,
            dart_strings: Vec::new(),
        }
    }

    pub(super) fn mode(&self) -> LegacyMode {
        self.mode.expect("bundled mode")
    }

    pub(super) fn token(&mut self, stream: &mut StringStream<'_>) -> Option<Cow<'static, str>> {
        self.token_with(stream, &DEFAULT_CONFIG)
    }

    fn token_with(
        &mut self,
        stream: &mut StringStream<'_>,
        config: &LegacyClikeConfig,
    ) -> Option<Cow<'static, str>> {
        if self.blocked {
            return None;
        }
        let index = self.context.len() - 1;
        if stream.sol() {
            self.context[index].align.get_or_insert(false);
            self.indented = stream.indentation() as i128;
            self.start_of_line = true;
        }
        if stream.eat_space() {
            self.maybe_eol(stream, config);
            return None;
        }
        let mut control = TokenControl::default();
        let mut style = match self.scan.take() {
            Some(Scan::Callback(scan)) => {
                self.scan = Some(Scan::Callback(scan.clone()));
                units::callback(stream, self, |s, state| (scan.0)(s, state))
            }
            Some(scan) => scan.read(self, stream).map(Cow::Borrowed),
            None => base(self, stream, &mut control, config),
        };
        if self.blocked {
            stream.set_pos(stream.start()).unwrap();
            return None;
        }
        if matches!(style.as_deref(), Some("comment" | "meta")) {
            return style;
        }
        if control.reset_align {
            self.context[index].align = None;
        } else {
            self.context[index].align.get_or_insert(true);
        }

        let kind = self.context[index].kind;
        let punc = control.punc;
        match punc {
            Some(Punctuation::Char(';' | ':')) => self.pop_statements(),
            Some(Punctuation::Char(',')) if comma_ends_statement(stream) => self.pop_statements(),
            Some(Punctuation::Char('{')) => self.push(stream, Kind::Delimiter('}')),
            Some(Punctuation::Char('[')) => self.push(stream, Kind::Delimiter(']')),
            Some(Punctuation::Char('(')) => self.push(stream, Kind::Delimiter(')')),
            Some(Punctuation::Char('}')) => {
                self.pop_statements();
                if self.current_context().kind == Kind::Delimiter('}') {
                    self.pop();
                }
                self.pop_statements();
            }
            Some(Punctuation::Char(ch)) if kind == Kind::Delimiter(ch) => self.pop(),
            _ if config.indent_statements
                && !matches!(self.mode, Some(LegacyMode::Scala | LegacyMode::Kotlin))
                && (matches!(kind, Kind::Top | Kind::Delimiter('}'))
                    || (kind == Kind::Statement && punc == Some(Punctuation::NewStatement))) =>
            {
                self.push(stream, Kind::Statement);
            }
            _ => {}
        }

        if style.as_deref() == Some("variable")
            && (self.prev_token.as_deref() == Some("def")
                || (self.type_first_definitions(config)
                    && self.type_before(stream, stream.start())
                    && self.is_top_scope()
                    && remaining(stream)
                        .trim_start_matches(js_space)
                        .starts_with('(')))
        {
            style = Some(Cow::Borrowed("def"));
        }
        if let Some(callbacks) = &config.callbacks {
            style = units::callback(stream, self, |s, state| {
                callbacks.token(s, state, style.as_deref())
            })
            .style(style);
        } else if let Some(hook) = config.token_hook {
            style = hook(stream, style.as_deref()).style(style);
        } else if let Some(replacement) = self.style_hook(stream, style.as_deref()) {
            style = Some(Cow::Borrowed(replacement));
        }
        if style.as_deref() == Some("def")
            && (!config.style_defs || self.mode == Some(LegacyMode::Ceylon))
        {
            style = Some(Cow::Borrowed("variable"));
        }
        self.start_of_line = false;
        self.prev_token = if control.def_keyword {
            Some(Cow::Borrowed("def"))
        } else if style.as_deref().is_some_and(|s| !s.is_empty()) {
            style.clone()
        } else {
            punc.map(|p| match p {
                Punctuation::Char(ch) => Cow::Owned(ch.to_string()),
                Punctuation::NewStatement => Cow::Borrowed("newstatement"),
            })
        };
        self.maybe_eol(stream, config);
        style
    }

    pub(super) fn indent(&self, text_after: &str, unit: usize) -> Option<i128> {
        self.indent_with(text_after, unit, &DEFAULT_CONFIG)
    }

    fn indent_with(
        &self,
        text_after: &str,
        unit: usize,
        config: &LegacyClikeConfig,
    ) -> Option<i128> {
        if self.scan.is_some()
            || (self.type_at_end_of_line == LegacyClikeLineType::Bool(true) && self.is_top_scope())
        {
            return None;
        }
        let first = text_after.chars().next();
        let mut index = self.context.len() - 1;
        let closing = first.is_some_and(|ch| self.context[index].kind == Kind::Delimiter(ch));
        if self.context[index].kind == Kind::Statement && first == Some('}') {
            index -= 1;
        }
        while self.skip_indent(&self.context[index], config) {
            index -= 1;
        }
        let context = &self.context[index];
        if let Some(callbacks) = &config.callbacks {
            let units: Vec<_> = if self.retain_stalls {
                text_after
                    .chars()
                    .map(super::unit_document::line::decode)
                    .collect()
            } else {
                text_after.encode_utf16().collect()
            };
            if let Some(column) = callbacks.indent(self, context, &units, unit) {
                return Some(column);
            }
        } else if let Some(hook) = config.indent_hook {
            let indented = context
                .indented
                .clamp(isize::MIN as i128, isize::MAX as i128) as isize;
            let selected = LegacyClikeIndentContext {
                kind: context.kind,
                indented,
                column: context.column,
                align: context.align,
            };
            if let Some(column) = hook(selected, text_after, unit) {
                return Some(column as i128);
            }
        }
        let unit = unit as i128;
        if config.allman_indentation && matches!(first, Some('{' | '(')) {
            while !matches!(self.context[index].kind, Kind::Top | Kind::Delimiter('}')) {
                index -= 1;
            }
            return Some(self.context[index].indented);
        }
        if self.mode == Some(LegacyMode::Kotlin) {
            let after_close = matches!(self.prev_token.as_deref(), Some("}" | ")"));
            if after_close && text_after.is_empty() {
                return Some(self.indented);
            }
            if (self.prev_token.as_deref() == Some("operator")
                && text_after != "}"
                && self.current_context().kind != Kind::Delimiter('}'))
                || ((after_close || self.prev_token.as_deref() == Some("variable"))
                    && first == Some('.'))
            {
                return Some(context.indented.saturating_add(unit * 2));
            }
            if context.align == Some(true) && context.kind == Kind::Delimiter('}') {
                return Some(
                    context
                        .indented
                        .saturating_add(if closing { 0 } else { unit }),
                );
            }
        }
        if context.kind == Kind::Top {
            return Some(context.indented.saturating_add(unit));
        }
        let statement_unit = if config.statement_indent_unit == 0 {
            unit
        } else {
            config.statement_indent_unit as i128
        };
        let width = if context.kind == Kind::Statement {
            context.indented.saturating_add(if first == Some('{') {
                0
            } else {
                statement_unit
            })
        } else if context.align == Some(true)
            && (!config.dont_align_calls || context.kind != Kind::Delimiter(')'))
        {
            context.column as i128 + i128::from(!closing)
        } else if context.kind == Kind::Delimiter(')') && !closing {
            context.indented.saturating_add(statement_unit)
        } else if !closing {
            let switch_block = self.context[index - 1].info.as_deref() == Some("switch");
            let extra_switch = switch_block && !starts_case_or_default(text_after);
            context
                .indented
                .saturating_add(unit.saturating_mul(1 + i128::from(extra_switch)))
        } else {
            context.indented
        };
        Some(width)
    }

    pub fn contexts(&self) -> &[LegacyClikeContext] {
        &self.context
    }

    pub fn current_context_mut(&mut self) -> &mut LegacyClikeContext {
        self.context.last_mut().unwrap()
    }

    pub fn tokenizer(&self) -> Option<LegacyClikeTokenizer> {
        self.scan.clone().map(LegacyClikeTokenizer)
    }

    pub fn set_tokenizer(&mut self, tokenizer: Option<LegacyClikeTokenizer>) {
        self.scan = tokenizer.map(|t| t.0);
    }

    pub fn current_context(&self) -> &LegacyClikeContext {
        self.context.last().unwrap()
    }

    fn skip_indent(&self, context: &LegacyClikeContext, config: &LegacyClikeConfig) -> bool {
        if context.kind != Kind::Statement {
            return false;
        }
        if let Some(pattern) = config
            .patterns
            .as_ref()
            .and_then(|p| p.dont_indent_statements.as_ref())
        {
            let word = context.info_utf16().unwrap_or_default();
            return pattern.lock().unwrap().test(&word);
        }
        let word = context.info.as_deref().unwrap_or("");
        (self.is_cpp() && word == "template")
            || (self.is_objective() && word.starts_with('@') && !word.contains(js_line_terminator))
            || config
                .dont_indent_statements
                .as_ref()
                .is_some_and(|p| p.is_match(word))
    }

    fn push(&mut self, stream: &StringStream<'_>, kind: Kind) {
        let parent = self.current_context();
        let info = (kind == Kind::Statement)
            .then(|| units::spelling(stream))
            .flatten()
            .map(Arc::from);
        let unpaired_info = (kind == Kind::Statement && info.is_none()).then(|| {
            stream
                .current()
                .chars()
                .map(super::unit_document::line::decode)
                .collect()
        });
        let indented = if kind != Kind::Statement && parent.kind == Kind::Statement {
            parent.indented
        } else {
            self.indented
        };
        self.context.push(LegacyClikeContext {
            kind,
            info,
            unpaired_info,
            align: None,
            column: stream.column_utf16(),
            indented,
        });
    }

    fn pop(&mut self) {
        let context = self.context.pop().unwrap();
        if let Kind::Delimiter(_) = context.kind {
            self.indented = context.indented;
        }
    }

    fn pop_statements(&mut self) {
        while self.current_context().kind == Kind::Statement {
            self.pop();
        }
    }

    fn is_top_scope(&self) -> bool {
        !self.context.windows(2).any(|pair| {
            pair[1].kind == Kind::Delimiter('}') && pair[0].info.as_deref() != Some("namespace")
        })
    }

    fn type_before(&self, stream: &StringStream<'_>, pos: usize) -> bool {
        let prefix = &stream.line()[..pos];
        let mut tail = prefix.trim_end_matches(js_space).chars().rev();
        let punctuation = match tail.next() {
            Some('*' | ']') => tail.next().is_some_and(|ch| !js_space(ch)),
            Some('>') => {
                tail.next().is_some_and(|ch| !matches!(ch, '-' | ' '))
                    && tail.next().is_some_and(|ch| !js_space(ch))
            }
            _ => false,
        };
        matches!(self.prev_token.as_deref(), Some("variable" | "type"))
            || punctuation
            || prefix.ends_with('*')
            || (self.type_at_end_of_line == LegacyClikeLineType::Bool(true)
                && stream.column_utf16() == stream.indentation())
    }

    fn maybe_eol(&mut self, stream: &StringStream<'_>, config: &LegacyClikeConfig) {
        if self.type_first_definitions(config) && stream.eol() && self.is_top_scope() {
            self.type_at_end_of_line = if self.type_before(stream, stream.pos()) {
                LegacyClikeLineType::Bool(true)
            } else {
                LegacyClikeLineType::Undefined
            };
        }
    }

    fn type_first_definitions(&self, config: &LegacyClikeConfig) -> bool {
        config.type_first_definitions
            || matches!(
                self.mode,
                Some(
                    LegacyMode::C
                        | LegacyMode::Cpp
                        | LegacyMode::ObjectiveC
                        | LegacyMode::ObjectiveCpp
                        | LegacyMode::CSharp
                        | LegacyMode::Java
                        | LegacyMode::Squirrel
                        | LegacyMode::Ceylon
                )
            )
    }

    fn is_cpp(&self) -> bool {
        matches!(self.mode, Some(LegacyMode::Cpp | LegacyMode::ObjectiveCpp))
    }

    fn is_objective(&self) -> bool {
        matches!(
            self.mode,
            Some(LegacyMode::ObjectiveC | LegacyMode::ObjectiveCpp)
        )
    }

    fn style_hook(&self, stream: &StringStream<'_>, style: Option<&str>) -> Option<&'static str> {
        if self.mode == Some(LegacyMode::Ceylon)
            && self.prev_token.as_deref() == Some(".")
            && matches!(style, Some("variable" | "type"))
        {
            return Some("variableName.special");
        }
        if style == Some("variable") {
            if self.mode == Some(LegacyMode::Dart) {
                let word = stream.current().trim_start_matches(['_', '$']);
                if word.starts_with(|ch: char| ch.is_ascii_uppercase())
                    && word.chars().all(identifier_ascii)
                {
                    return Some("type");
                }
            } else if self.is_cpp()
                && stream.peek() == Some('(')
                && matches!(self.prev_token.as_deref(), None | Some(";" | "}"))
            {
                static CONSTRUCTOR: LazyLock<Regex> =
                    LazyLock::new(|| Regex::new(r"([a-zA-Z0-9_]+)::~?([a-zA-Z0-9_]+)$").unwrap());
                if CONSTRUCTOR
                    .captures(stream.current())
                    .is_some_and(|m| m[1] == m[2])
                {
                    return Some("def");
                }
            }
        }
        None
    }
}

fn remaining<'line>(stream: &StringStream<'line>) -> &'line str {
    &stream.line()[stream.pos()..]
}

fn word_ascii(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn identifier_ascii(ch: char) -> bool {
    word_ascii(ch) || ch == '$'
}

fn starts_case_or_default(line: &str) -> bool {
    ["case", "default"].into_iter().any(|prefix| {
        line.strip_prefix(prefix)
            .is_some_and(|tail| !tail.starts_with(word_ascii))
    })
}

fn comma_ends_statement(stream: &StringStream<'_>) -> bool {
    let tail = remaining(stream).trim_start_matches(js_space);
    tail.is_empty()
        || tail
            .strip_prefix("//")
            .is_some_and(|tail| !tail.contains(js_line_terminator))
}
