//! Stream language adapter for one native [`Text`] document.
//!
//! Positions are original UTF-8 byte offsets. Explicitly indexed text keeps
//! its stored line boundaries. For raw text, LF, CRLF, and lone CR each end a
//! logical line by default. Display wrapping does not affect these lines.

use std::{collections::HashMap, fmt, num::NonZeroUsize, ops::Range, sync::Arc};

use codemirror_state::{
    Assoc, ChangeSet, EditError, LanguageData, Text, line_projection::editor_lines,
};
use codemirror_stream_parser::{StreamParser, StringStream, TokenizeError, read_token};

use crate::{
    HighlightTag, IndentContext, IndentOptions, TokenTable, highlight::Style, indent::indent_text,
};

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
        let parsed = self.parse_suffix(lines, 0, state, settings)?;
        Ok(StreamDocument {
            language: self,
            text,
            projected_lines,
            lone_cr_breaks,
            settings,
            parsed,
        })
    }

    fn parse_suffix(
        &self,
        text: &Text,
        start: usize,
        mut state: M::State,
        settings: StreamSettings,
    ) -> Result<Parsed<M::State>, TokenizeError> {
        let mut parsed = Parsed {
            lines: Vec::new(),
            tokens: Vec::new(),
        };
        let mut styles = HashMap::new();
        let mut from = start;
        let mut cursor = text.cursor_range(start, text.len()).unwrap();
        while let Some(segment) = cursor.next() {
            let mut next = from + segment.len();
            let line = if cursor.line_break() {
                ""
            } else {
                if let Some(ending) = cursor.next() {
                    debug_assert!(cursor.line_break());
                    next += ending.len();
                }
                segment
            };
            parsed.lines.push(Checkpoint {
                start: from,
                token_index: parsed.tokens.len(),
                state: self.mode.copy_state(&state),
            });
            if line.is_empty() {
                self.mode.blank_line(&mut state, settings.indent_unit);
            } else {
                const LAST_TOKEN_START: usize = 10_000;
                let mut stream = StringStream::new(line, settings.tab_size, settings.indent_unit);
                let mut units = 0;
                while !stream.eol() {
                    let token = read_token(&self.mode, &mut state, from, &mut stream)?;
                    if let Some(raw_style) = token.style.filter(|style| !style.is_empty())
                        && let Some(style) = styles.entry(raw_style).or_insert_with_key(|raw| {
                            Style::resolve(raw, &self.token_table).map(Arc::new)
                        })
                    {
                        if self.mode.merge_tokens()
                            && let Some(last) = parsed.tokens.last_mut()
                            && last.range.end == token.range.start
                            && last.style == *style
                        {
                            last.range.end = token.range.end;
                        } else {
                            parsed.tokens.push(CachedToken {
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
            }
            from = next;
        }
        // Do not call blank_line for an empty document or a final empty line.
        // Indentation at EOF can reuse the final state, including the state
        // of a last line whose tokenization stopped at the line limit.
        parsed.lines.push(Checkpoint {
            start: from,
            token_index: parsed.tokens.len(),
            state,
        });
        Ok(parsed)
    }
}

struct Parsed<S> {
    lines: Vec<Checkpoint<S>>,
    tokens: Vec<CachedToken>,
}

struct Checkpoint<S> {
    start: usize,
    token_index: usize,
    state: S,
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
        self.text.slice(range.clone())?;
        let tokens = &self.parsed.tokens;
        let start = tokens.partition_point(|token| token.range.end <= range.start);
        let end = if range.is_empty() {
            start
        } else {
            tokens.partition_point(|token| token.range.start < range.end)
        };
        Some(tokens[start..end].iter().map(move |token| HighlightSpan {
            range: token.range.start.max(range.start)..token.range.end.min(range.end),
            tags: &token.style.tags,
        }))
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
    /// into a logical line to replay. With no indentation override, a query at
    /// EOF uses the saved final parse state.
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
        let line_index = self.line_index(position);
        let line_start = self.parsed.lines[line_index].start;
        // CodeMirror limits the distance from its resume position to 10,000
        // UTF-16 units. A previous chunk can resume one unit past a later line's
        // start. Use that upper bound with our per-line checkpoints.
        const MAX_INDENT_SCAN_DISTANCE: usize = 10_000;
        let limit = MAX_INDENT_SCAN_DISTANCE + usize::from(line_start != 0);
        if position - line_start > limit {
            let end = position - usize::from(lines.splits_raw_crlf(position));
            if lines.as_str()[line_start..end]
                .encode_utf16()
                .nth(limit)
                .is_some()
            {
                return Ok(None);
            }
        }
        // An override can affect state on any earlier line. Do not reuse
        // checkpoints made with the document's original indentation.
        let first = if options.override_indentation.is_some() {
            0
        } else {
            line_index
        };
        let mut state = mode.copy_state(&self.parsed.lines[first].state);
        for (index, checkpoint) in self.parsed.lines[first..=line_index].iter().enumerate() {
            let start = checkpoint.start;
            if start == position {
                break;
            }
            let line = lines.line(first + index + 1).unwrap().text;
            if line.is_empty() {
                mode.blank_line(&mut state, self.settings.indent_unit);
            } else {
                let mut stream =
                    StringStream::new(line, self.settings.tab_size, self.settings.indent_unit);
                if let Some(column) = options.override_indentation.and_then(|get| get(start)) {
                    stream = stream.with_indentation_override(column);
                }
                let limit = (position - start).min(line.len());
                while stream.pos() < limit {
                    read_token(mode, &mut state, start, &mut stream)?;
                }
            }
        }
        let text = indent_text(context.line_at(position, Assoc::After).unwrap().text);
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
            self.line_index(self.syntax_lines().line_at(start).unwrap().range.start)
        };
        let checkpoint = &self.parsed.lines[index];
        let state = self.language.mode.copy_state(&checkpoint.state);
        let new = self
            .language
            .parse_suffix(lines, checkpoint.start, state, self.settings)
            .map_err(StreamUpdateError::Tokenize)?;
        let token_index = checkpoint.token_index;
        self.parsed.tokens.truncate(token_index);
        self.parsed.tokens.extend(new.tokens);
        self.parsed.lines.truncate(index);
        self.parsed
            .lines
            .extend(new.lines.into_iter().map(|mut line| {
                line.token_index += token_index;
                line
            }));
        self.text = text;
        self.projected_lines = projected_lines;
        Ok(())
    }

    fn line_index(&self, position: usize) -> usize {
        self.parsed
            .lines
            .partition_point(|line| line.start <= position)
            - 1
    }
}

fn project_lines(text: &Text, lone_cr_breaks: bool) -> Option<Text> {
    if lone_cr_breaks && !text.has_explicit_lines() {
        editor_lines(text.as_str())
    } else {
        None
    }
}
