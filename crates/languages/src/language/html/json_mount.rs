use std::{fmt, ops::Range};

use crate::{
    Text,
    language::{
        IndentOptions, StreamSettings,
        json::JsonDocument,
        lezer::{ParseError, SyntaxTree},
    },
    language_data::{JsonLanguage, NativeSyntax},
    line_projection::NormalizedInput,
};

use super::{HighlightSpan, HtmlCustomDocument, OriginalSource};

pub(super) struct ConfiguredJsonMount {
    language: JsonLanguage,
    parsed: Option<Result<Parsed, MountError>>,
}

#[derive(Debug)]
struct Parsed {
    document: JsonDocument,
    ranged: Option<(usize, SyntaxTree)>,
}

#[derive(Debug)]
enum MountError {
    Compact(ParseError),
    Original(ParseError),
}

impl fmt::Debug for ConfiguredJsonMount {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConfiguredJsonMount")
            .field("parsed", &self.parsed)
            .finish()
    }
}

impl ConfiguredJsonMount {
    pub(super) fn new(language: JsonLanguage) -> Self {
        Self {
            language,
            parsed: None,
        }
    }

    pub(super) fn parse(
        &mut self,
        text: Text,
        original: Option<OriginalSource<'_>>,
        range: Range<usize>,
    ) {
        self.parsed = Some(self.parse_mount(text, original, range));
    }

    fn parse_mount(
        &self,
        text: Text,
        original: Option<OriginalSource<'_>>,
        range: Range<usize>,
    ) -> Result<Parsed, MountError> {
        if let Some(input) = original {
            let pieces = (input.pieces)(range);
            if pieces.len() > 1 {
                match self.parse_ranged(text.clone(), input.text, &pieces) {
                    Ok(parsed) => return Ok(parsed),
                    Err(error) if self.language.is_strict() => {
                        return Err(MountError::Original(error));
                    }
                    Err(_) => (),
                }
            }
        }
        let snapshot = self
            .language
            .parse_for_editor(text, StreamSettings::default())
            .map_err(MountError::Compact)?;
        let NativeSyntax::Json(document) = snapshot.into_syntax() else {
            unreachable!("a JSON handle parses JSON");
        };
        Ok(Parsed {
            document,
            ranged: None,
        })
    }

    fn parse_ranged(
        &self,
        text: Text,
        source: &Text,
        pieces: &[Range<usize>],
    ) -> Result<Parsed, ParseError> {
        let origin = pieces[0].start;
        let end = pieces.last().expect("nonempty mount pieces").end;
        let envelope = source
            .slice_owned(origin..end)
            .ok_or(ParseError::InvalidInputRange {
                offset: origin,
                end,
            })?;
        let normalized = NormalizedInput::for_text(&envelope, true);
        let ranges = pieces
            .iter()
            .map(|piece| {
                normalized.normalized_byte(piece.start - origin)
                    ..normalized.normalized_byte(piece.end - origin)
            })
            .collect::<Vec<_>>();
        let mut tree = self
            .language
            .parse_ranges(&normalized.text, &ranges)
            .map_err(|error| error.map_offset(|at| origin + normalized.original_byte(at)))?;
        tree.project_glr_ranges(|at| normalized.original_byte(at));

        let mut compact = 0;
        let starts = pieces
            .iter()
            .map(|piece| {
                let at = compact;
                compact += piece.len();
                at
            })
            .collect::<Vec<_>>();
        debug_assert_eq!(compact, text.len());
        let document = JsonDocument::from_projected_tree(text, &tree, true, |at| {
            let source_at = origin + at;
            let index = pieces.partition_point(|piece| piece.end <= source_at);
            pieces.get(index).map_or(compact, |piece| {
                starts[index] + source_at.saturating_sub(piece.start)
            })
        });
        Ok(Parsed {
            document,
            ranged: Some((origin, tree)),
        })
    }

    fn parsed(&self) -> Option<&Parsed> {
        self.parsed.as_ref()?.as_ref().ok()
    }

    pub(super) fn document(&self) -> Option<&JsonDocument> {
        Some(&self.parsed()?.document)
    }

    pub(super) fn ranged_tree(&self) -> Option<(usize, &SyntaxTree)> {
        let (origin, tree) = self.parsed()?.ranged.as_ref()?;
        Some((*origin, tree))
    }

    pub(super) fn error(&self, source_at: impl FnOnce(usize) -> usize) -> Option<ParseError> {
        Some(match self.parsed.as_ref()?.as_ref().err()? {
            MountError::Compact(error) => error.map_offset(source_at),
            MountError::Original(error) => *error,
        })
    }
}

impl HtmlCustomDocument for ConfiguredJsonMount {
    fn highlights(&self, range: Range<usize>) -> Vec<HighlightSpan<'_>> {
        self.document()
            .map_or_else(Vec::new, |doc| HtmlCustomDocument::highlights(doc, range))
    }

    fn foldable(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        self.document()?.foldable(line_start, line_end)
    }

    fn indentation(
        &self,
        position: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
    ) -> Option<usize> {
        HtmlCustomDocument::indentation(self.document()?, position, settings, options)
    }
}
