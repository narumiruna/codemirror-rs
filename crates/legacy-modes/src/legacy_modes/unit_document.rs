//! Saved lexer states and token extents in original UTF-16 coordinates.
use super::{LegacyMode, LegacyState, State};
use codemirror_language::{HighlightSpan, StreamSettings, highlight::Style};
use codemirror_state::{EditError, utf16};
use codemirror_stream_parser::{StreamParser, TokenizeError, read_token};
use std::{borrow::Cow, collections::HashMap, fmt, ops::Range, sync::Arc};

pub(super) mod line;
use line::Line;
mod field;
mod render;
pub use render::LegacyRenderSpan;

/// One unmerged lexer token in original UTF-16 units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyUnitToken<'a> {
    pub range: Range<usize>,
    pub style: Option<Cow<'a, str>>,
}

#[derive(Debug)]
pub enum LegacyUnitError {
    Edit(EditError),
    NoProgress { position: usize },
    ReplacedLine { position: usize },
}
impl fmt::Display for LegacyUnitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Edit(e) => write!(f, "invalid stream document edit: {e:?}"),
            Self::NoProgress { position } => {
                write!(f, "stream parser did not advance at unit {position}")
            }
            Self::ReplacedLine { position } => {
                write!(f, "stream parser replaced the line at unit {position}")
            }
        }
    }
}
impl std::error::Error for LegacyUnitError {}
fn error(e: TokenizeError, line: &Line, from: usize) -> LegacyUnitError {
    match e {
        TokenizeError::NoProgress { position } => LegacyUnitError::NoProgress {
            position: from + line.unit(position),
        },
        TokenizeError::ReplacedLine { position } => LegacyUnitError::ReplacedLine {
            position: from + line.unit(position),
        },
    }
}

/// The scalar codec is private to the lexer. Raw hooks and syntax validators
/// decode its spelling; the host always counts original units, not the UTF-16
/// length of the private scanner characters.
#[derive(Clone, Debug, Default)]
pub(super) struct UnitDecode(bool);
impl UnitDecode {
    pub(super) fn binding<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if !self.0 || !text.chars().any(|c| c as u32 > 0xffff) {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(String::from_utf16_lossy(&self.units(text)))
        }
    }
    pub(super) fn units(&self, text: &str) -> Vec<u16> {
        text.chars().map(line::decode).collect()
    }
}

#[derive(Clone)]
struct Span {
    range: Range<usize>,
    style: Arc<Style>,
}
#[derive(Clone)]
struct Checkpoint<S> {
    from: usize,
    token: usize,
    state: S,
    chunk_start: usize,
    chunk_units: usize,
}
#[derive(Clone)]
struct Parsed<S> {
    checkpoints: Vec<Checkpoint<S>>,
    spans: Vec<Span>,
}

/// A unit-indexed stream document. Edits retain unaffected line checkpoints.
#[derive(Clone)]
pub struct LegacyUnitDocument<M: StreamParser = LegacyMode> {
    mode: M,
    settings: StreamSettings,
    source: utf16::Text,
    initial: M::State,
    parsed: Parsed<M::State>,
}
impl LegacyMode {
    pub fn parse_utf16(
        self,
        source: utf16::Text,
        settings: StreamSettings,
    ) -> Result<LegacyUnitDocument, LegacyUnitError> {
        let mut state: LegacyState = self.start_state(settings.indent_unit);
        match &mut state.0 {
            State::Simple(_, inner) => inner.decode = Some(UnitDecode(true)),
            State::Historical(inner) => inner.retain_stalls(),
            State::Clike(inner) => inner.retain_stalls = true,
            State::TemplateStreams(inner) => inner.set_unit_decode(UnitDecode(true)),
            _ => {}
        }
        LegacyUnitDocument::new(self, source, settings, state)
    }
}
impl<M: StreamParser> LegacyUnitDocument<M> {
    pub(super) fn new(
        mode: M,
        source: utf16::Text,
        settings: StreamSettings,
        initial: M::State,
    ) -> Result<Self, LegacyUnitError> {
        let parsed = Self::suffix(
            &mode,
            &source,
            settings,
            1,
            mode.copy_state(&initial),
            (0, 0),
        )?;
        Ok(Self {
            mode,
            source,
            settings,
            initial,
            parsed,
        })
    }
    fn suffix(
        mode: &M,
        text: &utf16::Text,
        settings: StreamSettings,
        number: usize,
        mut state: M::State,
        (mut chunk_start, mut chunk_units): (usize, usize),
    ) -> Result<Parsed<M::State>, LegacyUnitError> {
        let mut parsed = Parsed {
            checkpoints: Vec::new(),
            spans: Vec::<Span>::new(),
        };
        let mut styles = HashMap::new();
        let table = Default::default();
        for n in number..=text.line_count() {
            let stored = text.line(n).unwrap();
            let from = stored.range.start;
            parsed.checkpoints.push(Checkpoint {
                from,
                token: parsed.spans.len(),
                state: mode.copy_state(&state),
                chunk_start,
                chunk_units,
            });
            if from == text.len() {
                break;
            }
            let line = Line::new(stored.text.to_units());
            let has_break = n < text.line_count();
            let content_lf = line.text() == "\n" && has_break;
            if line.is_empty() || line.text() == "\n" {
                mode.blank_line(&mut state, settings.indent_unit);
                // A content LF is a blank parser step, separate from a stored break.
                if content_lf {
                    chunk_units += 1;
                    if chunk_units >= 512 {
                        chunk_start = stored.range.end;
                        chunk_units = 0;
                        parsed.checkpoints.push(Checkpoint {
                            from: chunk_start,
                            token: parsed.spans.len(),
                            state: mode.copy_state(&state),
                            chunk_start,
                            chunk_units,
                        });
                    }
                    mode.blank_line(&mut state, settings.indent_unit);
                }
            } else {
                let mut s = line.stream(settings.tab_size, settings.indent_unit);
                while !s.eol() {
                    let start = line.unit(s.pos());
                    let t = read_token(mode, &mut state, 0, &mut s)
                        .map_err(|e| error(e, &line, from))?;
                    if let Some(raw) = t.style.filter(|s| !s.is_empty())
                        && let Some(style) = styles
                            .entry(raw)
                            .or_insert_with_key(|r| Style::resolve(r, &table).map(Arc::new))
                    {
                        let range = from + start..from + line.unit(s.pos());
                        if mode.merge_tokens()
                            && let Some(last) = parsed.spans.last_mut()
                            && last.range.end == range.start
                            && last.style == *style
                        {
                            last.range.end = range.end;
                        } else {
                            parsed.spans.push(Span {
                                range,
                                style: style.clone(),
                            });
                        }
                    }
                    if start > 10_000 {
                        break;
                    }
                }
            }
            chunk_units += line.len() - usize::from(content_lf) + usize::from(has_break);
            if chunk_units >= 512 {
                chunk_start = stored.range.end + usize::from(has_break);
                chunk_units = 0;
            }
        }
        if parsed
            .checkpoints
            .last()
            .is_none_or(|p| p.from != text.len())
        {
            parsed.checkpoints.push(Checkpoint {
                from: text.len(),
                token: parsed.spans.len(),
                state,
                chunk_start,
                chunk_units,
            });
        }
        Ok(parsed)
    }
    /// Original stored lines. Each stored break occupies one unit.
    pub fn text(&self) -> &utf16::Text {
        &self.source
    }
    /// Clip merged highlights to a range in the original text.
    pub fn tokens(&self, range: Range<usize>) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        (range.start <= range.end && range.end <= self.source.len()).then(|| {
            let spans = &self.parsed.spans[self
                .parsed
                .spans
                .partition_point(|s| s.range.end <= range.start)..];
            spans
                .iter()
                .take_while(move |s| s.range.start < range.end && range.start < range.end)
                .map(move |s| HighlightSpan {
                    range: s.range.start.max(range.start)..s.range.end.min(range.end),
                    tags: &s.style.tags,
                })
        })
    }
    /// Replay from the pinned 512-unit chunk boundary for signed indentation.
    pub fn indentation(&self, position: usize) -> Result<Option<i128>, LegacyUnitError> {
        let Some(target) = self.source.line_at(position) else {
            return Ok(None);
        };
        let points = &self.parsed.checkpoints;
        let start = if position == self.source.len() {
            position
        } else {
            points[points.partition_point(|p| p.from <= position) - 1].chunk_start
        };
        if position - start > 10_000 + usize::from(start != 0) {
            return Ok(None);
        }
        let at = points.binary_search_by_key(&start, |p| p.from).unwrap();
        let mut state = self.mode.copy_state(&points[at].state);
        let resume = if start == 0 || start == self.source.len() {
            start
        } else {
            start + 1
        };
        if resume < position {
            for n in self.source.line_at(resume).unwrap().number..=target.number {
                let stored = self.source.line(n).unwrap();
                let from = stored.range.start;
                if from >= position {
                    break;
                }
                let line = Line::new(stored.text.to_units());
                if line.is_empty() {
                    self.mode.blank_line(&mut state, self.settings.indent_unit);
                }
                let mut s = line.stream(self.settings.tab_size, self.settings.indent_unit);
                let limit = line.byte((position - from).min(line.len()));
                while s.pos() < limit {
                    read_token(&self.mode, &mut state, 0, &mut s)
                        .map_err(|e| error(e, &line, from))?;
                }
            }
        }
        let line = Line::new(target.text.to_units());
        let after = line
            .text()
            .trim_start_matches(super::js_space)
            .split(super::js_line_terminator)
            .next()
            .unwrap_or("");
        Ok(self
            .mode
            .indent_signed(&state, after, self.settings.indent_unit))
    }
    /// Read every raw token, including unstyled tokens beyond the host line limit.
    pub fn raw_tokens(&self) -> Result<Vec<LegacyUnitToken<'_>>, LegacyUnitError> {
        let mut tokens = Vec::new();
        let mut state = self.mode.copy_state(&self.initial);
        for n in 1..=self.source.line_count() {
            let stored = self.source.line(n).unwrap();
            let from = stored.range.start;
            let line = Line::new(stored.text.to_units());
            if line.is_empty() {
                self.mode.blank_line(&mut state, self.settings.indent_unit);
            }
            let mut s = line.stream(self.settings.tab_size, self.settings.indent_unit);
            while !s.eol() {
                let t = read_token(&self.mode, &mut state, 0, &mut s)
                    .map_err(|e| error(e, &line, from))?;
                tokens.push(LegacyUnitToken {
                    range: from + line.unit(t.range.start)..from + line.unit(t.range.end),
                    style: t.style,
                });
            }
        }
        Ok(tokens)
    }
    /// Keep only complete chunks before the edit and its 25-unit open-end margin.
    /// A cached line inside a chunk is not a reusable fragment: replaying too
    /// little changes the calls to shared global and sticky regexp objects.
    pub fn apply_changes(&mut self, changes: &utf16::ChangeSet) -> Result<(), LegacyUnitError> {
        let source = changes.apply(&self.source).map_err(LegacyUnitError::Edit)?;
        let Some((old, _, _)) = changes.iter_changes(true).next() else {
            return Ok(());
        };
        let before = old.start.saturating_sub(25);
        let points = &self.parsed.checkpoints;
        let end = points.partition_point(|p| p.from <= before);
        let index = points[..end]
            .iter()
            .rposition(|p| {
                p.from == p.chunk_start
                    && self
                        .source
                        .line_at(p.from)
                        .is_some_and(|line| line.range.start == p.from)
            })
            .unwrap_or(0);
        let line = self.source.line_at(points[index].from).unwrap();
        let p = &self.parsed.checkpoints[index];
        let token = p.token;
        let mut parsed = Self::suffix(
            &self.mode,
            &source,
            self.settings,
            line.number,
            self.mode.copy_state(&p.state),
            (p.chunk_start, p.chunk_units),
        )?;
        self.parsed.spans.truncate(token);
        self.parsed.spans.append(&mut parsed.spans);
        self.parsed.checkpoints.truncate(index);
        self.parsed
            .checkpoints
            .extend(parsed.checkpoints.into_iter().map(|mut p| {
                p.token += token;
                p
            }));
        self.source = source;
        Ok(())
    }
}
