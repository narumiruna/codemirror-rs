//! Stream language adapter for one native [`Text`] document.
//!
//! Positions are original UTF-8 byte offsets. Explicitly indexed text keeps
//! its stored line boundaries. For raw text, LF, CRLF, and lone CR each end a
//! logical line by default. Display wrapping does not affect these lines.
//! A content chunk equal to LF is parsed as blank without changing the
//! stored line boundaries.

use std::{
    borrow::Cow,
    collections::HashMap,
    fmt,
    num::NonZeroUsize,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use codemirror_state::{
    Assoc, ChangeSet, EditError, LanguageData, Text, TextCursor, line_projection::editor_lines,
};
use codemirror_stream_parser::{StreamParser, StringStream, TokenizeError, read_token};

use crate::{
    HighlightTag, IndentContext, IndentOptions, TokenTable, highlight::Style, indent::indent_text,
};

pub mod viewport;

type StyleCache<'a> = HashMap<Cow<'a, str>, Option<Arc<Style>>>;

/// Tab size and indent unit width in columns.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StreamSettings {
    pub tab_size: NonZeroUsize,
    pub indent_unit: usize,
}

impl Default for StreamSettings {
    fn default() -> Self {
        Self {
            tab_size: NonZeroUsize::new(4).unwrap(),
            indent_unit: 2,
        }
    }
}

/// A parser and its document-wide language data and style definitions.
pub struct StreamLanguage<M: StreamParser> {
    mode: M,
    data: LanguageData,
    token_table: TokenTable,
    indent: Option<IndentFn<M>>,
}

type IndentFn<M> = Box<
    dyn Fn(&M, &<M as StreamParser>::State, &str, &IndentContext<'_>) -> Option<usize>
        + Send
        + Sync,
>;

impl<M: StreamParser> StreamLanguage<M> {
    pub fn new(mode: M) -> Self {
        Self {
            mode,
            data: LanguageData::default(),
            token_table: TokenTable::default(),
            indent: None,
        }
    }

    /// Set the parser's default language data.
    pub fn with_language_data(mut self, data: LanguageData) -> Self {
        self.data = data;
        self
    }

    /// Set custom tag names for the parser's token styles.
    pub fn with_token_table(mut self, table: TokenTable) -> Self {
        self.token_table = table;
        self
    }

    /// Set an indent function that can inspect the full indentation context.
    /// The context keeps the source text, but its line queries use the same
    /// logical breaks as the parser. If absent, use [`StreamParser::indent`].
    pub fn with_indent(
        mut self,
        indent: impl Fn(&M, &M::State, &str, &IndentContext<'_>) -> Option<usize>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.indent = Some(Box::new(indent));
        self
    }

    pub fn name(&self) -> &str {
        self.mode.name().unwrap_or("")
    }

    /// Return the configured document-wide language data without parsing text.
    pub fn language_data(&self) -> &LanguageData {
        &self.data
    }

    /// Parse a complete document with one mode state. On a long line the
    /// last token can start just beyond 10,000 UTF-16 units. The rest of the
    /// line is not tokenized and does not update the mode state.
    /// For consistent replay, modes must derive results from their state,
    /// stream, and settings.
    /// [`StreamParser::copy_state`] must copy the parts of state the mode changes.
    pub fn parse(
        &self,
        text: Text,
        settings: StreamSettings,
    ) -> Result<StreamDocument<'_, M>, TokenizeError> {
        self.parse_with_lone_cr_breaks(text, settings, true)
    }

    /// Parse with the given policy for raw text. If `lone_cr_breaks` is false,
    /// only stored LF and CRLF end a line. Explicitly indexed text always uses
    /// its stored boundaries. Edits retain this policy and all source bytes.
    pub fn parse_with_lone_cr_breaks(
        &self,
        text: Text,
        settings: StreamSettings,
        lone_cr_breaks: bool,
    ) -> Result<StreamDocument<'_, M>, TokenizeError> {
        let state = self.mode.start_state(settings.indent_unit);
        let projected_lines = project_lines(&text, lone_cr_breaks);
        let lines = projected_lines.as_ref().unwrap_or(&text);
        let parsed = self.parse_suffix(lines, 0, state, settings, ChunkProgress::default())?;
        Ok(StreamDocument {
            language: self,
            text,
            projected_lines,
            lone_cr_breaks,
            settings,
            parsed,
            indented_from: AtomicUsize::new(NO_OVERRIDE_ORIGIN),
        })
    }

    fn parse_suffix(
        &self,
        text: &Text,
        start: usize,
        mut state: M::State,
        settings: StreamSettings,
        mut chunk: ChunkProgress,
    ) -> Result<Parsed<M::State>, TokenizeError> {
        let mut parsed = Parsed {
            checkpoints: Vec::new(),
            tokens: Vec::new(),
        };
        let mut styles = HashMap::new();
        let mut from = start;
        let mut after_single_lf = false;
        let mut cursor = text.cursor_range(start, text.len()).unwrap();
        while let Some(line) = StreamLine::next(&mut cursor, from) {
            // Keep the logical line checkpoint. Only save state between the
            // content LF and its break if a pinned chunk ends there.
            if !after_single_lf || chunk.start == from {
                parsed.checkpoints.push(Checkpoint {
                    start: from,
                    token_index: parsed.tokens.len(),
                    state: self.mode.copy_state(&state),
                    chunk,
                });
            }
            after_single_lf = line.single_lf;
            self.parse_line(
                line.text,
                from,
                &mut state,
                settings,
                &mut styles,
                &mut parsed.tokens,
            )?;
            chunk.advance(&line);
            from = line.end;
        }
        // Do not call blank_line for an empty document or a final empty line.
        // Indentation at EOF can reuse the final state, including the state
        // of a last line whose tokenization stopped at the line limit.
        parsed.checkpoints.push(Checkpoint {
            start: from,
            token_index: parsed.tokens.len(),
            state,
            chunk,
        });
        Ok(parsed)
    }

    fn parse_line<'a>(
        &'a self,
        line: &str,
        from: usize,
        state: &mut M::State,
        settings: StreamSettings,
        styles: &mut StyleCache<'a>,
        tokens: &mut Vec<CachedToken>,
    ) -> Result<(), TokenizeError> {
        if line.is_empty() {
            self.mode.blank_line(state, settings.indent_unit);
            return Ok(());
        }
        const LAST_TOKEN_START: usize = 10_000;
        let mut stream = StringStream::new(line, settings.tab_size, settings.indent_unit);
        let mut units = 0;
        while !stream.eol() {
            let token = read_token(&self.mode, state, from, &mut stream)?;
            if let Some(raw_style) = token.style.filter(|style| !style.is_empty())
                && let Some(style) = styles
                    .entry(raw_style)
                    .or_insert_with_key(|raw| Style::resolve(raw, &self.token_table).map(Arc::new))
            {
                if self.mode.merge_tokens()
                    && let Some(last) = tokens.last_mut()
                    && last.range.end == token.range.start
                    && last.style == *style
                {
                    last.range.end = token.range.end;
                } else {
                    tokens.push(CachedToken {
                        range: token.range,
                        style: Arc::clone(style),
                    });
                }
            }
            if units > LAST_TOKEN_START || stream.eol() {
                break;
            }
            units += token.text.encode_utf16().count();
        }
        Ok(())
    }
}

struct StreamLine<'a> {
    text: &'a str,
    end: usize,
    has_break: bool,
    single_lf: bool,
}

impl<'a> StreamLine<'a> {
    fn next(cursor: &mut TextCursor<'a>, from: usize) -> Option<Self> {
        let segment = cursor.next()?;
        let is_break = cursor.line_break();
        let single_lf = !is_break && segment == "\n";
        // The pin treats a chunk equal to LF as empty, even if it is
        // content. Leave any recorded break after it for the next step.
        let (text, ending) = if is_break || single_lf {
            ("", Some(segment))
        } else {
            let ending = cursor.next();
            debug_assert!(ending.is_none() || cursor.line_break());
            (segment, ending)
        };
        Some(Self {
            text,
            end: from + text.len() + ending.map_or(0, str::len),
            has_break: ending.is_some(),
            single_lf,
        })
    }
}

const STREAM_CHUNK_SIZE: usize = 512;
const MAX_INDENT_SCAN_DISTANCE: usize = 10_000;
const NO_OVERRIDE_ORIGIN: usize = usize::MAX;

// The pin ends each chunk after the first parsing step that reaches
// 512 UTF-16 units. Save these boundaries for full-document indentation replay.
#[derive(Clone, Copy, Default)]
struct ChunkProgress {
    start: usize,
    units: usize,
}

impl ChunkProgress {
    fn advance(&mut self, line: &StreamLine<'_>) -> bool {
        let remaining = STREAM_CHUNK_SIZE - self.units;
        self.units +=
            line.text.encode_utf16().take(remaining).count() + usize::from(line.has_break);
        if self.units < STREAM_CHUNK_SIZE {
            return false;
        }
        *self = Self {
            start: line.end,
            units: 0,
        };
        true
    }
}

struct Parsed<S> {
    checkpoints: Vec<Checkpoint<S>>,
    tokens: Vec<CachedToken>,
}

struct Checkpoint<S> {
    start: usize,
    token_index: usize,
    state: S,
    chunk: ChunkProgress,
}

struct CachedToken {
    range: Range<usize>,
    style: Arc<Style>,
}

/// A styled token, clipped to the requested UTF-8 byte range.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HighlightSpan<'a> {
    pub range: Range<usize>,
    pub tags: &'a [HighlightTag],
}

/// Failure to apply and parse an edit. The document remains unchanged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamUpdateError {
    Edit(EditError),
    Tokenize(TokenizeError),
}

impl fmt::Display for StreamUpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Edit(error) => write!(f, "invalid stream document edit: {error:?}"),
            Self::Tokenize(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for StreamUpdateError {}

/// The parsed language services for a document.
pub struct StreamDocument<'a, M: StreamParser> {
    language: &'a StreamLanguage<M>,
    text: Text,
    projected_lines: Option<Text>,
    lone_cr_breaks: bool,
    settings: StreamSettings,
    parsed: Parsed<M::State>,
    indented_from: AtomicUsize,
}

impl<M: StreamParser> StreamDocument<'_, M> {
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// Logical lines used by this parser, with the same byte positions as
    /// the original text. Returns the original text when no projection is needed.
    pub fn syntax_lines(&self) -> &Text {
        self.projected_lines.as_ref().unwrap_or(&self.text)
    }

    /// Whether lone CR is treated as a line ending in raw text.
    pub fn uses_lone_cr_breaks(&self) -> bool {
        self.lone_cr_breaks
    }

    /// Query styled tokens in a byte range. The parse behind the query includes
    /// earlier lines and the full text of each affected line, not just the range.
    /// Return `None` for a reversed or invalid UTF-8 byte range.
    pub fn tokens(&self, range: Range<usize>) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        self.text
            .is_valid_range(range.clone())
            .then(|| clipped_tokens(&self.parsed.tokens, range))
    }

    /// Get the range of the styled token on the selected side of a byte position.
    pub fn token_range_at(&self, position: usize, side: Assoc) -> Option<Range<usize>> {
        let tokens = &self.parsed.tokens;
        let index = tokens.partition_point(|token| {
            token.range.start < position || side == Assoc::After && token.range.start == position
        });
        let token = tokens.get(index.checked_sub(1)?)?;
        (position < token.range.end || side == Assoc::Before && position == token.range.end)
            .then(|| token.range.clone())
    }

    /// Get parser data at a valid UTF-8 byte position, including the end.
    /// The same data applies at every position in a stream document.
    pub fn language_data_at(&self, position: usize) -> Option<&LanguageData> {
        self.text
            .as_str()
            .is_char_boundary(position)
            .then_some(&self.language.data)
    }

    /// Get the mode's indentation at a byte position, or `None` if the mode
    /// gives no indentation, the position is invalid, or the query is too far
    /// from the resume position to replay. Without an override, an interior
    /// query replays from the preceding parse chunk and a query at EOF uses
    /// the saved final state. With an override, later queries use the first
    /// query's line until it is more than 10,000 UTF-16 units behind them.
    /// Replay can read a content LF within a stored line.
    pub fn indentation(
        &self,
        position: usize,
        options: IndentOptions<'_>,
    ) -> Result<Option<usize>, TokenizeError> {
        let Some(context) = IndentContext::new(&self.text, position, self.settings, options) else {
            return Ok(None);
        };
        let lines = self.syntax_lines();
        let context = context.with_lines(lines);
        let mode = &self.language.mode;
        let override_indentation = options.override_indentation;
        let origin = override_indentation.and_then(|_| {
            let start = self.indented_from.load(Ordering::Relaxed);
            (start != NO_OVERRIDE_ORIGIN
                && !indent_distance_exceeds(lines, start, position, MAX_INDENT_SCAN_DISTANCE))
            .then_some(start)
        });
        let before = origin.unwrap_or(position);
        let scan_start = if before == lines.len() {
            before
        } else {
            self.checkpoint_at(before).chunk.start
        };
        // The pin resumes one UTF-16 unit after a saved chunk.
        if indent_distance_exceeds(
            lines,
            scan_start,
            position,
            MAX_INDENT_SCAN_DISTANCE + usize::from(scan_start != 0),
        ) {
            return Ok(None);
        }
        let start = if scan_start == 0 || scan_start == lines.len() {
            scan_start
        } else {
            resume_after_chunk(lines, scan_start)
        };
        let mut state = mode.copy_state(&self.checkpoint_at(scan_start).state);
        if start < position {
            let mut line = lines.line_at(start).unwrap();
            while line.range.start < position {
                let from = line.range.start;
                if line.text.is_empty() {
                    mode.blank_line(&mut state, self.settings.indent_unit);
                } else {
                    let mut stream = StringStream::new(
                        line.text,
                        self.settings.tab_size,
                        self.settings.indent_unit,
                    );
                    if let Some(column) = override_indentation.and_then(|get| get(from)) {
                        stream = stream.with_indentation_override(column);
                    }
                    let limit = position.min(line.range.end) - from;
                    while stream.pos() < limit {
                        read_token(mode, &mut state, from, &mut stream)?;
                    }
                }
                if position <= line.range.end {
                    break;
                }
                line = lines.line(line.number + 1).unwrap();
            }
        }
        let line = context.line_at(position, Assoc::After).unwrap();
        if override_indentation.is_some() && origin.is_none() {
            self.indented_from
                .store(line.range.start, Ordering::Relaxed);
        }
        let text = indent_text(line.text);
        Ok(match &self.language.indent {
            Some(indent) => indent(mode, &state, text, &context),
            None => mode.indent(&state, text, self.settings.indent_unit),
        })
    }

    /// Apply changes in old-document coordinates. Reparse from the first
    /// affected logical line, or from the start if the edit switches between
    /// explicit line boundaries and a raw view with projected lone CR.
    pub fn apply_changes(&mut self, changes: &ChangeSet) -> Result<(), StreamUpdateError> {
        let desc = changes
            .desc(self.text.len())
            .map_err(StreamUpdateError::Edit)?;
        let Some((old, _)) = desc.changed_ranges().next() else {
            return Ok(());
        };
        let mut text = self.text.clone();
        changes
            .apply_to(&mut text)
            .map_err(StreamUpdateError::Edit)?;
        let projected_lines = project_lines(&text, self.lone_cr_breaks);
        let lines = projected_lines.as_ref().unwrap_or(&text);
        let index = if (self.projected_lines.is_some() || projected_lines.is_some())
            && self.text.has_explicit_lines() != text.has_explicit_lines()
        {
            // A change in projection can affect lines before the edit.
            0
        } else {
            // An edit after a lone CR can put the old line start inside CRLF.
            let start = old.start - usize::from(lines.splits_raw_crlf(old.start));
            // At EOF, use the last line's start, not the saved final state.
            self.checkpoint_index(self.syntax_lines().line_at(start).unwrap().range.start)
        };
        let checkpoint = &self.parsed.checkpoints[index];
        let state = self.language.mode.copy_state(&checkpoint.state);
        let new = self
            .language
            .parse_suffix(
                lines,
                checkpoint.start,
                state,
                self.settings,
                checkpoint.chunk,
            )
            .map_err(StreamUpdateError::Tokenize)?;
        let token_index = checkpoint.token_index;
        self.parsed.tokens.truncate(token_index);
        self.parsed.tokens.extend(new.tokens);
        self.parsed.checkpoints.truncate(index);
        self.parsed
            .checkpoints
            .extend(new.checkpoints.into_iter().map(|mut point| {
                point.token_index += token_index;
                point
            }));
        self.text = text;
        self.projected_lines = projected_lines;
        *self.indented_from.get_mut() = NO_OVERRIDE_ORIGIN;
        Ok(())
    }

    fn checkpoint_at(&self, position: usize) -> &Checkpoint<M::State> {
        &self.parsed.checkpoints[self.checkpoint_index(position)]
    }

    fn checkpoint_index(&self, position: usize) -> usize {
        self.parsed
            .checkpoints
            .partition_point(|point| point.start <= position)
            - 1
    }
}

fn clipped_tokens(
    tokens: &[CachedToken],
    range: Range<usize>,
) -> impl Iterator<Item = HighlightSpan<'_>> {
    let start = tokens.partition_point(|token| token.range.end <= range.start);
    let end = if range.is_empty() {
        start
    } else {
        tokens.partition_point(|token| token.range.start < range.end)
    };
    tokens[start..end].iter().map(move |token| HighlightSpan {
        range: token.range.start.max(range.start)..token.range.end.min(range.end),
        tags: &token.style.tags,
    })
}

fn indent_distance_exceeds(text: &Text, start: usize, end: usize, mut limit: usize) -> bool {
    if end.saturating_sub(start) <= limit {
        return false;
    }
    let end = end - usize::from(text.splits_raw_crlf(end));
    let mut cursor = text.cursor_range(start, end).unwrap();
    while let Some(segment) = cursor.next() {
        let units = if cursor.line_break() {
            1
        } else {
            segment.encode_utf16().take(limit + 1).count()
        };
        let Some(remaining) = limit.checked_sub(units) else {
            return true;
        };
        limit = remaining;
    }
    false
}

// The pin starts replay one UTF-16 unit after the chunk boundary. If that
// lands inside a supplementary scalar, all representable probes after the
// boundary still replay its whole line.
fn resume_after_chunk(text: &Text, start: usize) -> usize {
    let line = text.line_at(start).unwrap();
    match line.text[start - line.range.start..].chars().next() {
        Some(ch) if ch.len_utf16() == 1 => start + ch.len_utf8(),
        Some(_) => start,
        None => text.line(line.number + 1).unwrap().range.start,
    }
}

fn project_lines(text: &Text, lone_cr_breaks: bool) -> Option<Text> {
    if lone_cr_breaks && !text.has_explicit_lines() {
        editor_lines(text.as_str())
    } else {
        None
    }
}
