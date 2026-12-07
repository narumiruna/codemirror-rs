//! Opt-in, caller-driven publication of stream highlight and indentation prefixes.
//!
//! A round reads logical lines through a 512 UTF-16 unit chunk or the
//! requested cutoff, whichever is closer. It finishes any line it starts.
//! Rounds within one prefix resume live work. After a prefix completes,
//! extension or a verified unread-tail edit reuses a checkpoint before the
//! open end and replays the remaining lines.

use std::{
    fmt,
    ops::Range,
    sync::{Arc, LazyLock, atomic::AtomicUsize},
};

use codemirror_state::{
    ChangeDesc, EditorState, Extension, Facet, StateContext, StatePublication, Text,
};
use codemirror_stream_parser::{StreamParser, TokenizeError};
use codemirror_view::view::{
    ViewportBinding, ViewportConfig, ViewportJob, ViewportOutput, viewport_worker,
};

use crate::IndentOptions;

use super::{
    CachedToken, ChunkProgress, HighlightSpan, IndentReplay, NO_OVERRIDE_ORIGIN, StreamLanguage,
    StreamLine, StreamSettings, clipped_tokens, project_lines,
};

/// Configure prefix highlighting and indentation for a native view. Each round
/// reads up to 512 UTF-16 units or the cutoff, then finishes the current line.
/// Positions in the output are raw UTF-8 bytes. Logical lines and fixed parser
/// settings work as in [`StreamLanguage::parse`].
///
/// Work starts at the beginning of the document. A larger prefix restarts
/// at the last checkpoint at least 25 logical units before the old end.
/// Unread-tail edits can reuse the same checkpoints only if the original
/// prefix bytes and logical lines still match. Other edits and parser
/// replacements restart work. This worker does not skip offscreen text.
/// Mode states must be `Send + Sync + 'static` to share checkpoints in editor snapshots.
pub struct StreamViewport<M: StreamParser> {
    language: Arc<StreamLanguage<M>>,
    settings: StreamSettings,
}

impl<M: StreamParser + Send + Sync + 'static> StreamViewport<M> {
    pub fn new(language: Arc<StreamLanguage<M>>, settings: StreamSettings) -> Self {
        Self { language, settings }
    }

    /// Install this configuration as the view's viewport worker. The state
    /// does not parse on its own. Read published highlights with
    /// [`StreamViewportOutput::published`] and query indentation with
    /// [`StreamViewportOutput::indentation`]. To stage coverage, use
    /// [`EditorView::ensure_viewport`](codemirror_view::view::EditorView::ensure_viewport).
    /// To stage and publish it, use
    /// [`EditorView::force_viewport`](codemirror_view::view::EditorView::force_viewport).
    pub fn extension(self: &Arc<Self>) -> Extension
    where
        M::State: Send + Sync + 'static,
    {
        let attachment: Arc<dyn StreamAttachment> = self.clone();
        Extension::group([ACTIVE.of(attachment), viewport_worker(bind_stream)])
    }
}

trait StreamAttachment: Send + Sync {
    fn bind(self: Arc<Self>, binding: ViewportBinding<'_>);
}

impl<M: StreamParser + Send + Sync + 'static> StreamAttachment for StreamViewport<M>
where
    M::State: Send + Sync + 'static,
{
    fn bind(self: Arc<Self>, binding: ViewportBinding<'_>) {
        binding.bind(self);
    }
}

type Attachment = Arc<dyn StreamAttachment>;
static ACTIVE: LazyLock<Facet<Attachment, Option<Attachment>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&Attachment]| inputs.first().map(|input| (*input).clone()))
});

fn bind_stream(binding: ViewportBinding<'_>) {
    if let Some(config) = active(&binding.state().context()) {
        config.bind(binding);
    }
}

fn active(state: &StateContext<'_>) -> Option<Attachment> {
    state
        .facet(&ACTIVE)
        .expect("valid stream viewport facet")
        .as_ref()
        .clone()
}

#[doc(hidden)]
#[derive(Debug)]
pub struct StreamViewportPublication(Arc<StreamViewportOutput>);

impl StatePublication for StreamViewportPublication {
    fn retain(&self, start: &StateContext<'_>, next: &StateContext<'_>) -> bool {
        active(start)
            .zip(active(next))
            .is_some_and(|(old, new)| Arc::ptr_eq(&old, &new))
    }
}

impl<M: StreamParser + Send + Sync + 'static> ViewportConfig for StreamViewport<M>
where
    M::State: Send + Sync + 'static,
{
    type Job = StreamViewportJob<M>;
    type Publication = StreamViewportPublication;

    fn viewport_job(&self, text: Text) -> Self::Job {
        let state = self.language.mode.start_state(self.settings.indent_unit);
        let projected = project_lines(&text, true);
        StreamViewportJob {
            language: self.language.clone(),
            settings: self.settings,
            text,
            projected,
            position: 0,
            state,
            chunks: Vec::new(),
            checkpoints: Vec::new(),
            open_end: false,
        }
    }

    fn rebind_viewport_job(&self, job: &mut Self::Job, text: &Text, changes: &ChangeDesc) -> bool {
        let end = job.position;
        if end == 0
            || end == job.text.len()
            || !Arc::ptr_eq(&self.language, &job.language)
            || self.settings != job.settings
            || changes.length() != job.text.len()
            || changes.new_length() != text.len()
            || changes
                .changed_ranges()
                .next()
                .is_none_or(|(old, _)| old.start < end)
        {
            return false;
        }
        // Projection alone cannot distinguish a lone CR from LF. Keep the
        // retained byte ranges tied to their original input as well.
        if !text.range_eq(0..end, job.text.slice(0..end).unwrap()) {
            return false;
        }
        let projected = project_lines(text, true);
        if !same_lines_through(job.lines(), projected.as_ref().unwrap_or(text), end) {
            return false;
        }
        job.restart_from_open_fragment();
        job.text = text.clone();
        job.projected = projected;
        true
    }

    fn publication_output(publication: &Self::Publication) -> &Arc<StreamViewportOutput> {
        &publication.0
    }

    fn publication(output: Arc<StreamViewportOutput>) -> Self::Publication {
        StreamViewportPublication(output)
    }
}

/// A staged or published stream prefix in original UTF-8 byte offsets.
/// Clone the snapshot's `Arc` to keep it across later publications or edits.
pub struct StreamViewportOutput {
    text: Text,
    end: usize,
    chunks: Vec<TokenChunk>,
    indent: Box<dyn IndentSnapshot>,
}

impl StreamViewportOutput {
    /// Get the stream prefix published in this state, if any. This does not
    /// read the view's private stage or run the parser.
    pub fn published(state: &EditorState) -> Option<&Arc<Self>> {
        state
            .publication::<StreamViewportPublication>()
            .map(|publication| &publication.0)
    }

    /// Query the mode's indentation from the prefix published in `state`.
    /// Use the saved chunk state and replay on a private copy where necessary.
    /// This does not start or advance the viewport worker or read private stages.
    /// Return `None` without replay outside the published prefix, at invalid
    /// positions (including inside a raw CRLF), or beyond the replay limit.
    pub fn indentation(
        state: &EditorState,
        position: usize,
        options: IndentOptions<'_>,
    ) -> Result<Option<usize>, TokenizeError> {
        Self::indentation_signed(state, position, options)
            .map(|n| n.map(super::indentation::applied_column))
    }

    /// Read the signed lexer result from the published prefix before applying
    /// it to a nonnegative editor column. Does not advance the worker.
    pub fn indentation_signed(
        state: &EditorState,
        position: usize,
        options: IndentOptions<'_>,
    ) -> Result<Option<i128>, TokenizeError> {
        let Some(output) = Self::published(state) else {
            return Ok(None);
        };
        if position > output.end || output.text.splits_raw_crlf(position) {
            return Ok(None);
        }
        output.indent.at(&output.text, position, options)
    }

    /// Return styled tokens clipped to the byte range. Return `None` for
    /// an invalid range or if any part is outside this prefix.
    pub fn tokens(&self, range: Range<usize>) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        if range.end > self.end || !self.text.is_valid_range(range.clone()) {
            return None;
        }
        let start = self
            .chunks
            .partition_point(|chunk| chunk.end <= range.start);
        let end = if range.is_empty() {
            start
        } else {
            self.chunks.partition_point(|chunk| chunk.start < range.end)
        };
        Some(
            self.chunks[start..end]
                .iter()
                .flat_map(move |chunk| clipped_tokens(&chunk.tokens, range.clone())),
        )
    }
}

impl ViewportOutput for StreamViewportOutput {
    fn parsed_to(&self) -> usize {
        self.end
    }

    fn complete(&self) -> bool {
        self.end == self.text.len()
    }
}

impl fmt::Debug for StreamViewportOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamViewportOutput")
            .field("parsed_to", &self.end)
            .field("complete", &self.complete())
            .finish_non_exhaustive()
    }
}

trait IndentSnapshot: Send + Sync {
    fn at(
        &self,
        text: &Text,
        position: usize,
        options: IndentOptions<'_>,
    ) -> Result<Option<i128>, TokenizeError>;
}

struct StreamIndentSnapshot<M: StreamParser> {
    language: Arc<StreamLanguage<M>>,
    projected: Option<Text>,
    settings: StreamSettings,
    checkpoints: Vec<SavedState<M::State>>,
    indented_from: AtomicUsize,
}

impl<M: StreamParser + Send + Sync> IndentSnapshot for StreamIndentSnapshot<M>
where
    M::State: Send + Sync,
{
    fn at(
        &self,
        text: &Text,
        position: usize,
        options: IndentOptions<'_>,
    ) -> Result<Option<i128>, TokenizeError> {
        IndentReplay {
            language: &self.language,
            text,
            lines: self.projected.as_ref().unwrap_or(text),
            settings: self.settings,
            indented_from: &self.indented_from,
        }
        .at(position, options, |before| {
            let index = self
                .checkpoints
                .partition_point(|point| point.end <= before);
            index.checked_sub(1).map_or((0, None), |index| {
                let point = &self.checkpoints[index];
                (point.end, Some(point.state.as_ref()))
            })
        })
    }
}

#[derive(Clone)]
struct SavedState<S> {
    end: usize,
    state: Arc<S>,
}

#[derive(Clone)]
struct TokenChunk {
    start: usize,
    end: usize,
    tokens: Arc<[CachedToken]>,
}

#[doc(hidden)]
pub struct StreamViewportJob<M: StreamParser> {
    language: Arc<StreamLanguage<M>>,
    settings: StreamSettings,
    text: Text,
    projected: Option<Text>,
    position: usize,
    state: M::State,
    chunks: Vec<TokenChunk>,
    checkpoints: Vec<SavedState<M::State>>,
    open_end: bool,
}

impl<M: StreamParser + Send + Sync + 'static> StreamViewportJob<M>
where
    M::State: Send + Sync + 'static,
{
    fn lines(&self) -> &Text {
        self.projected.as_ref().unwrap_or(&self.text)
    }

    fn restart_from_open_fragment(&mut self) {
        const OPEN_END_MARGIN: usize = 25;
        let checkpoint = self.chunks.iter().rposition(|chunk| {
            self.cutoff_after(chunk.end, OPEN_END_MARGIN)
                .is_some_and(|end| end <= self.position)
        });
        if let Some(index) = checkpoint {
            self.state = self
                .language
                .mode
                .copy_state(&self.checkpoints[index].state);
            self.position = self.chunks[index].end;
            self.chunks.truncate(index + 1);
            self.checkpoints.truncate(index + 1);
        } else {
            self.state = self.language.mode.start_state(self.settings.indent_unit);
            self.position = 0;
            self.chunks.clear();
            self.checkpoints.clear();
        }
        self.open_end = false;
    }
}

fn same_lines_through(old: &Text, new: &Text, end: usize) -> bool {
    // Use whole chunks, not cursors cut off at `end`. An LF inserted there
    // can join a preceding lone CR and leave `end` inside a new CRLF break.
    let mut old = old.cursor();
    let mut new = new.cursor();
    let mut matched = 0;
    while matched < end {
        let Some(chunk) = old.next() else {
            return false;
        };
        if new.next() != Some(chunk) || old.line_break() != new.line_break() {
            return false;
        }
        matched += chunk.len();
    }
    matched == end
}

impl<M: StreamParser + Send + Sync + 'static> ViewportJob for StreamViewportJob<M>
where
    M::State: Send + Sync + 'static,
{
    type Output = StreamViewportOutput;
    type Error = TokenizeError;

    fn cutoff_after(&self, start: usize, mut units: usize) -> Option<usize> {
        let lines = self.lines();
        let mut cursor = lines.cursor_range(start, lines.len())?;
        let mut position = start;
        while units > 0 {
            let segment = cursor.next()?;
            if cursor.line_break() {
                units -= 1;
                position += segment.len();
            } else {
                for scalar in segment.chars() {
                    position += scalar.len_utf8();
                    units = units.saturating_sub(scalar.len_utf16());
                    if units == 0 {
                        break;
                    }
                }
            }
        }
        Some(position)
    }

    fn in_flight_progress(&self) -> Option<usize> {
        (self.position != 0).then_some(self.position)
    }

    fn advance(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<(usize, Option<Self::Output>), Self::Error> {
        if !self.text.is_char_boundary(upto) {
            return Ok((0, None));
        }
        if self.open_end && self.position < upto && rounds != 0 {
            self.restart_from_open_fragment();
        }
        let lines = self.projected.as_ref().unwrap_or(&self.text);
        let mut cursor = lines.cursor_range(self.position, lines.len()).unwrap();
        let mut styles = Default::default();
        let mut used = 0;
        while self.position < upto && used < rounds {
            let start = self.position;
            let mut progress = ChunkProgress::default();
            let mut tokens = Vec::new();
            while self.position < upto {
                let line =
                    StreamLine::next(&mut cursor, self.position).expect("nonempty stream prefix");
                self.language.parse_line(
                    line.text,
                    self.position,
                    &mut self.state,
                    self.settings,
                    &mut styles,
                    &mut tokens,
                )?;
                self.position = line.end;
                if progress.advance(&line) {
                    break;
                }
            }
            self.chunks.push(TokenChunk {
                start,
                end: self.position,
                tokens: tokens.into(),
            });
            self.checkpoints.push(SavedState {
                end: self.position,
                state: Arc::new(self.language.mode.copy_state(&self.state)),
            });
            used += 1;
        }
        let output = (self.position >= upto).then(|| {
            self.open_end = self.position > 0 && self.position < self.text.len();
            StreamViewportOutput {
                text: self.text.clone(),
                end: self.position,
                chunks: self.chunks.clone(),
                indent: Box::new(StreamIndentSnapshot {
                    language: self.language.clone(),
                    projected: self.projected.clone(),
                    settings: self.settings,
                    checkpoints: self.checkpoints.clone(),
                    indented_from: AtomicUsize::new(NO_OVERRIDE_ORIGIN),
                }),
            }
        });
        Ok((used, output))
    }
}
