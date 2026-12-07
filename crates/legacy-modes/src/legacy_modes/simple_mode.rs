//! Native `simpleMode` factory from `@codemirror/legacy-modes` 6.5.5.
//! See `docs/licenses/codemirror-legacy-modes.txt` for the upstream MIT notice.
//!
//! Patterns use `regress` ECMAScript syntax and retain only the ignore-case
//! and Unicode options, as upstream does. Non-Unicode patterns match UTF-16
//! units. The byte stream coalesces adjacent same-style halves. If the styles
//! differ, it cannot emit a byte token and `read_token` reports `NoProgress`.
//! Use [`SimpleMode::render`] for exact highlight ranges on scalar documents.
//! Dedent lookahead uses exact UTF-16 offsets, including inside surrogate pairs.
//! Patterns use the same bounded ECMAScript engine as the UTF-16 stream. An
//! execution limit stops the scanner instead of trying a lower-priority rule.
//!
//! Empty matches run their actions. The stream host stops after ten attempts
//! without progress. Checkpoints copy the stacks but share pending captures.

use std::{
    borrow::Cow,
    collections::{HashMap, VecDeque},
    fmt,
    sync::{Arc, Mutex},
};

use crate::{
    language::{LanguageData, StreamLanguage},
    stream_parser::{StreamParser, StringStream},
};

mod bundled;
mod pattern;

use super::unit_input::{Input, byte_token};
pub(super) use bundled::{bundled, data};
pub use pattern::SimpleMatch;
use pattern::{Found, Pattern};

/// Metadata and parser options for [`simple_mode`].
#[derive(Clone)]
pub struct SimpleModeOptions {
    pub name: Option<String>,
    pub dont_indent_states: Vec<String>,
    pub merge_tokens: bool,
    /// Document metadata. The other options affect the parser and are not
    /// automatically added as keys to this data.
    pub language_data: LanguageData,
}

impl Default for SimpleModeOptions {
    fn default() -> Self {
        Self {
            name: None,
            dont_indent_states: Vec::new(),
            merge_tokens: true,
            language_data: LanguageData::default(),
        }
    }
}

/// A rule tried in order in its state. The pattern is anchored to the cursor.
#[derive(Default)]
pub struct SimpleRule {
    /// The pattern source, without slash delimiters. The default is empty.
    pub regex: String,
    pub ignore_case: bool,
    pub unicode: bool,
    pub token: SimpleToken,
    pub sol: bool,
    /// Go to this state without changing the state stack.
    pub next: Option<String>,
    /// Save the current state, then go to this state.
    pub push: Option<String>,
    /// Restore the last saved state, if one exists.
    pub pop: bool,
    pub indent: bool,
    pub dedent: bool,
    /// When `Some(false)`, do not count this dedent in indentation queries.
    pub dedent_if_line_start: Option<bool>,
}

impl SimpleRule {
    pub fn new(regex: impl Into<String>) -> Self {
        Self {
            regex: regex.into(),
            ..Self::default()
        }
    }
}

/// A fixed or computed style. Fixed styles replace dots with spaces.
#[derive(Default)]
pub enum SimpleToken {
    #[default]
    None,
    Style(String),
    /// Styles for the numbered captures, in order. Use `None` for unstyled text.
    /// With two or more capture groups, the groups should partition the match
    /// into adjacent spans. Missing and empty captures emit no tokens.
    Groups(Vec<Option<String>>),
    /// Compute the style from a match. With two or more captures, only the
    /// first capture gets a style: the first item of the result, or the first
    /// scalar if it is a string. Later captures are unstyled, as upstream.
    Callback(Box<dyn Fn(SimpleMatch<'_>) -> SimpleTokenValue + Send + Sync>),
}

/// A callback result. Styles from callbacks do not replace dots with spaces.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum SimpleTokenValue {
    #[default]
    None,
    Style(String),
    Groups(Vec<Option<String>>),
}

/// A mode definition is invalid.
#[derive(Debug)]
pub enum SimpleModeError {
    MissingStart,
    DuplicateState(String),
    UnknownState(String),
    InvalidRegex {
        state: String,
        rule: usize,
        source: codemirror_stream_parser::utf16::RegExpError,
    },
}

impl fmt::Display for SimpleModeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingStart => f.write_str("simple mode is missing the start state"),
            Self::DuplicateState(state) => write!(f, "duplicate simple mode state {state:?}"),
            Self::UnknownState(state) => write!(f, "unknown simple mode state {state:?}"),
            Self::InvalidRegex {
                state,
                rule,
                source,
            } => {
                write!(
                    f,
                    "invalid regex in simple mode state {state:?}, rule {rule}: {source}"
                )
            }
        }
    }
}

impl std::error::Error for SimpleModeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidRegex { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// A compiled rule set. Use it with a [`StreamParser`] consumer, or use
/// [`Self::into_language`] to include its language data in document services.
#[derive(Clone)]
pub struct SimpleMode {
    start: usize,
    states: Arc<[RuleSet]>,
    has_indentation: bool,
    options: SimpleModeOptions,
}

struct RuleSet {
    rules: Vec<Rule>,
    dont_indent: bool,
}

struct Rule {
    pattern: Pattern,
    token: SimpleToken,
    transition: Transition,
    sol: bool,
    indent: bool,
    dedent: bool,
    scan_dedent: bool,
}

#[derive(Clone, Copy)]
enum Transition {
    Stay,
    Next(usize),
    Push(usize),
    Pop,
}

/// A snapshot of a [`SimpleMode`]. Use it only with the mode that created it.
#[derive(Clone, Debug)]
pub struct SimpleModeState {
    active: usize,
    stack: Vec<usize>,
    indent: Vec<usize>,
    pending: Option<Arc<Mutex<VecDeque<Pending>>>>,
    blocked: bool,
    pub(super) decode: Option<super::unit_document::UnitDecode>,
}

#[derive(Clone, Debug)]
struct Pending {
    units: usize,
    style: Option<String>,
}

/// Compile named rule lists. The `start` list is required.
/// When a rule has several transitions, `next` takes precedence over `push`,
/// which takes precedence over `pop`.
pub fn simple_mode(
    states: impl IntoIterator<Item = (impl Into<String>, Vec<SimpleRule>)>,
    options: SimpleModeOptions,
) -> Result<SimpleMode, SimpleModeError> {
    let mut lists = Vec::new();
    let mut names = HashMap::new();
    for (name, rules) in states {
        let name = name.into();
        if names.insert(name.clone(), lists.len()).is_some() {
            return Err(SimpleModeError::DuplicateState(name));
        }
        lists.push((name, rules));
    }
    let start = *names.get("start").ok_or(SimpleModeError::MissingStart)?;
    let lookup = |name: &str| {
        names
            .get(name)
            .copied()
            .ok_or_else(|| SimpleModeError::UnknownState(name.into()))
    };
    let mut has_indentation = false;
    let states: Vec<_> = lists
        .into_iter()
        .map(|(name, rules)| {
            let dont_indent = options.dont_indent_states.contains(&name);
            let rules = rules
                .into_iter()
                .enumerate()
                .map(|(index, rule)| {
                    let transition = if let Some(next) = &rule.next {
                        Transition::Next(lookup(next)?)
                    } else if let Some(push) = &rule.push {
                        Transition::Push(lookup(push)?)
                    } else if rule.pop {
                        Transition::Pop
                    } else {
                        Transition::Stay
                    };
                    let pattern = Pattern::new(&rule.regex, rule.ignore_case, rule.unicode)
                        .map_err(|source| SimpleModeError::InvalidRegex {
                            state: name.clone(),
                            rule: index,
                            source,
                        })?;
                    has_indentation |= rule.indent || rule.dedent;
                    Ok(Rule {
                        pattern,
                        token: normalize(rule.token),
                        transition,
                        sol: rule.sol,
                        indent: rule.indent,
                        dedent: rule.dedent,
                        scan_dedent: rule.dedent && rule.dedent_if_line_start != Some(false),
                    })
                })
                .collect::<Result<_, SimpleModeError>>()?;
            Ok(RuleSet { rules, dont_indent })
        })
        .collect::<Result<_, SimpleModeError>>()?;
    Ok(SimpleMode {
        start,
        states: states.into(),
        has_indentation,
        options,
    })
}

fn normalize(token: SimpleToken) -> SimpleToken {
    match token {
        SimpleToken::Style(style) if style.is_empty() => SimpleToken::None,
        SimpleToken::Style(style) => SimpleToken::Style(style.replace('.', " ")),
        SimpleToken::Groups(groups) => SimpleToken::Groups(
            groups
                .into_iter()
                .map(|style| style.map(|style| style.replace('.', " ")))
                .collect(),
        ),
        token => token,
    }
}

impl SimpleMode {
    pub fn language_data(&self) -> &LanguageData {
        &self.options.language_data
    }

    pub fn into_language(mut self) -> StreamLanguage<Self> {
        let data = std::mem::take(&mut self.options.language_data);
        StreamLanguage::new(self).with_language_data(data)
    }
}

impl StreamParser for SimpleMode {
    type State = SimpleModeState;

    fn name(&self) -> Option<&str> {
        self.options.name.as_deref()
    }

    fn start_state(&self, _indent_unit: usize) -> SimpleModeState {
        SimpleModeState {
            active: self.start,
            stack: Vec::new(),
            indent: Vec::new(),
            pending: None,
            blocked: false,
            decode: None,
        }
    }

    fn token(
        &self,
        stream: &mut StringStream<'_>,
        state: &mut SimpleModeState,
    ) -> Option<Cow<'_, str>> {
        if state.blocked {
            return None;
        }
        let tail = &stream.line()[stream.pos()..];
        let indent = || stream.indentation().saturating_add(stream.indent_unit());
        let sol = stream.sol();
        let token = if stream.has_unit_scalars() {
            let line = stream.encoded_line();
            let start = stream.unit_position();
            let (len, style) = self.step(Input::Units(&line.units()[start..]), sol, state, indent);
            (len <= line.len() - start).then(|| (line.byte(start + len) - stream.pos(), style))
        } else {
            byte_token(
                tail,
                |s: &Option<Cow<'_, str>>| {
                    self.merge_tokens() || s.as_deref().is_none_or(str::is_empty)
                },
                |s, first| self.step(s, first && sol, state, indent),
            )
        };
        let Some((bytes, style)) = token else {
            state.blocked = true;
            return None;
        };
        stream.set_pos(stream.pos() + bytes).unwrap();
        style
    }

    fn indent(
        &self,
        state: &SimpleModeState,
        text_after: &str,
        _indent_unit: usize,
    ) -> Option<usize> {
        let active = &self.states[state.active];
        if !self.has_indentation || active.dont_indent {
            return None;
        }
        let mut depth = state.indent.len();
        if depth == 0 {
            return Some(0);
        }
        let units: Vec<_> = state.decode.as_ref().map_or_else(
            || text_after.encode_utf16().collect(),
            |map| map.units(text_after),
        );
        let mut remaining = units.as_slice();
        // Pinned simpleMode scans repeated dedents in the active rule list
        // without applying the rules' state transitions.
        while depth > 0 && !remaining.is_empty() {
            let mut dedent = None;
            for rule in active.rules.iter().filter(|r| r.scan_dedent) {
                if let Some(m) = rule.pattern.find(remaining).ok()?
                    && let Some(text) = m.get(0).filter(|s| !s.is_empty())
                {
                    dedent = Some(text.len());
                    break;
                }
            }
            let Some(len) = dedent else {
                break;
            };
            depth -= 1;
            remaining = &remaining[len..];
        }
        Some(depth.checked_sub(1).map_or(0, |index| state.indent[index]))
    }

    fn merge_tokens(&self) -> bool {
        self.options.merge_tokens
    }
}

impl SimpleMode {
    /// Read one raw token on the original unit stream, without merging or
    /// projecting its boundaries. Use the ordinary start_state and copy_state.
    pub fn token_utf16(
        &self,
        stream: &mut codemirror_stream_parser::utf16::StringStream<'_>,
        state: &mut SimpleModeState,
    ) -> Option<Cow<'_, str>> {
        let tail = stream.string.get(usize::try_from(stream.pos).ok()?..)?;
        if tail.is_empty() {
            return None;
        }
        let (len, style) = self.step(Input::Units(tail), stream.sol(), state, || {
            stream.indentation().saturating_add(stream.indent_unit)
        });
        stream.pos += len as isize;
        style
    }

    // Matching and transitions always use units, independent of the output coordinates.
    fn step(
        &self,
        input: Input<'_>,
        sol: bool,
        state: &mut SimpleModeState,
        indent: impl Fn() -> usize,
    ) -> (usize, Option<Cow<'_, str>>) {
        if state.blocked {
            return (0, None);
        }
        if let Some(queue) = &state.pending {
            let mut queue = queue.lock().unwrap();
            let pending = queue.pop_front();
            let empty = queue.is_empty();
            drop(queue);
            if empty {
                state.pending = None;
            }
            // In JS, reading pend.text on an exhausted alias throws. Stop the
            // native stream rather than consuming an unrelated fallback token.
            let Some(pending) = pending else {
                state.blocked = true;
                return (0, None);
            };
            return (pending.units, pending.style.map(Cow::Owned));
        }
        let units = input.units(0..input.len());
        for rule in &self.states[state.active].rules {
            if rule.sol && !sol {
                continue;
            }
            let matched = match rule.pattern.find(&units) {
                Ok(Some(m)) => m,
                Ok(None) => continue,
                Err(_) => {
                    state.blocked = true;
                    return (0, None);
                }
            };
            let end = matched.get(0).unwrap().len();
            match rule.transition {
                Transition::Stay => {}
                Transition::Next(next) => state.active = next,
                Transition::Push(next) => {
                    state.stack.push(state.active);
                    state.active = next;
                }
                Transition::Pop => {
                    if let Some(previous) = state.stack.pop() {
                        state.active = previous;
                    }
                }
            }
            if rule.indent {
                state.indent.push(indent());
            }
            if rule.dedent {
                state.indent.pop();
            }
            let split = matched.captures().len() > 2
                && matches!(
                    rule.token,
                    SimpleToken::Groups(_) | SimpleToken::Callback(_)
                );
            let style = match &rule.token {
                SimpleToken::None => None,
                SimpleToken::Style(style) => Some(Cow::Borrowed(style.as_str())),
                SimpleToken::Groups(groups) => {
                    groups.first().and_then(Option::as_deref).map(Cow::Borrowed)
                }
                SimpleToken::Callback(callback) => {
                    match callback(Found::new(&input, &matched).as_match()) {
                        SimpleTokenValue::None => None,
                        SimpleTokenValue::Style(style) if split => {
                            style.chars().next().map(|ch| Cow::Owned(ch.to_string()))
                        }
                        SimpleTokenValue::Style(style) => Some(Cow::Owned(style)),
                        SimpleTokenValue::Groups(groups) => {
                            groups.into_iter().next().flatten().map(Cow::Owned)
                        }
                    }
                }
            };
            let mut len = end;
            if split {
                let mut pending = VecDeque::new();
                len = matched.get(1).map_or(0, |s| s.len());
                for (i, capture) in matched.captures().skip(1).enumerate().skip(1) {
                    if let Some(range) = capture.filter(|s| !s.is_empty()) {
                        let style = match &rule.token {
                            SimpleToken::Groups(groups) => groups.get(i).cloned().flatten(),
                            _ => None,
                        };
                        pending.push_back(Pending {
                            units: range.len(),
                            style,
                        });
                    }
                }
                state.pending = Some(Arc::new(Mutex::new(pending)));
            }
            return (len, style);
        }
        (1, None)
    }
}
