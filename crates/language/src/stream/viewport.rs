//! Opt-in, caller-driven publication of stream highlight prefixes.
//!
//! A round reads logical lines through a 512 UTF-16 unit chunk or the
//! requested cutoff, whichever is closer. It finishes any line it starts.
//! Later rounds continue with the live mode state. These snapshots do not
//! supply indentation, viewport skips, or fragment reuse across edits.

use std::{
    fmt,
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::{EditorState, Extension, Facet, StateContext, StatePublication, Text};
use codemirror_stream_parser::{StreamParser, TokenizeError};
use codemirror_view::view::{
    ViewportBinding, ViewportConfig, ViewportJob, ViewportOutput, viewport_worker,
};

use super::{
    CachedToken, ChunkProgress, HighlightSpan, StreamLanguage, StreamLine, StreamSettings,
    clipped_tokens, project_lines,
};

/// Configure prefix highlighting for a native view. Each round reads up to
/// 512 UTF-16 units or the requested cutoff, then finishes the current line.
/// Positions in the output are raw UTF-8 bytes. Logical lines and fixed parser
/// settings work as in [`StreamLanguage::parse`].
///
/// Work starts at the beginning of the document and continues with the live
/// mode state until an edit or parser replacement restarts it. This worker
/// does not skip offscreen text, reuse fragments across edits, or publish
/// indentation.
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
    /// [`StreamViewportOutput::published`]. To stage coverage, use
    /// [`EditorView::ensure_viewport`](codemirror_view::view::EditorView::ensure_viewport).
    /// To stage and publish it, use
    /// [`EditorView::force_viewport`](codemirror_view::view::EditorView::force_viewport).
    pub fn extension(self: &Arc<Self>) -> Extension {
        let attachment: Arc<dyn StreamAttachment> = self.clone();
        Extension::group([ACTIVE.of(attachment), viewport_worker(bind_stream)])
    }
}

trait StreamAttachment: Send + Sync {
    fn bind(self: Arc<Self>, binding: ViewportBinding<'_>);
}

impl<M: StreamParser + Send + Sync + 'static> StreamAttachment for StreamViewport<M> {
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

impl<M: StreamParser + Send + Sync + 'static> ViewportConfig for StreamViewport<M> {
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
        }
    }

    fn publication_output(publication: &Self::Publication) -> &Arc<StreamViewportOutput> {
        &publication.0
    }

    fn publication(output: Arc<StreamViewportOutput>) -> Self::Publication {
        StreamViewportPublication(output)
    }
}

/// A staged or published highlight prefix in original UTF-8 byte offsets.
/// Clone the snapshot's `Arc` to keep it across later publications or edits.
pub struct StreamViewportOutput {
    text: Text,
    end: usize,
    chunks: Vec<TokenChunk>,
}

impl StreamViewportOutput {
    /// Get the stream prefix published in this state, if any. This does not
    /// read the view's private stage or run the parser.
    pub fn published(state: &EditorState) -> Option<&Arc<Self>> {
        state
            .publication::<StreamViewportPublication>()
            .map(|publication| &publication.0)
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
}

impl<M: StreamParser> ViewportJob for StreamViewportJob<M> {
    type Output = StreamViewportOutput;
    type Error = TokenizeError;

    fn cutoff_after(&self, start: usize, mut units: usize) -> Option<usize> {
        let lines = self.projected.as_ref().unwrap_or(&self.text);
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
            used += 1;
        }
        let output = (self.position >= upto).then(|| StreamViewportOutput {
            text: self.text.clone(),
            end: self.position,
            chunks: self.chunks.clone(),
        });
        Ok((used, output))
    }
}
