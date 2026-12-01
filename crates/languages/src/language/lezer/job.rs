use crate::{ChangeDesc, Text, language_data::NativeLanguage};

use super::{NodeTypes, ParseError, Parser, SyntaxTree, session::RecoveringSession};
use crate::language::line_projection::{NormalizedInput, NormalizedOffsets, splits_crlf};

/// Work and output for one call to an owned LR parse job.
#[derive(Debug)]
pub struct LrParseStep {
    /// Live position rounds used in this call.
    pub rounds: usize,
    /// Work to build and project the output, separate from live rounds.
    pub output_work: usize,
    /// No tree means more rounds are necessary or the job has ended.
    pub output: Option<LrParseOutput>,
}

/// An owned tree with configured grammar rows and original UTF-8 byte ranges.
#[derive(Debug)]
pub struct LrParseOutput {
    pub tree: SyntaxTree,
    /// The requested prefix coverage. A token can take the root past it.
    pub parsed_to: usize,
    /// True only after the live parse finishes at real EOF.
    pub complete: bool,
    language: NativeLanguage,
}

impl LrParseOutput {
    pub fn language(&self) -> NativeLanguage {
        self.language
    }

    pub(crate) fn covers(&self, at: usize, len: usize) -> bool {
        self.parsed_to >= at && (at < len || self.complete)
    }
}

pub(in crate::language) fn rebind_normalized_tail(
    session: &mut RecoveringSession,
    old: &mut Text,
    offsets: &mut NormalizedOffsets,
    text: &Text,
    changes: &ChangeDesc,
    normalize: impl FnOnce(&str) -> NormalizedInput<'_>,
) -> bool {
    let Some((first, _)) = changes.changed_ranges().next() else {
        return false;
    };
    let start = first.start;
    if !old.is_char_boundary(start) || !text.is_char_boundary(start) {
        return false;
    }
    // Include any preceding CR in the edited region. It can become (or
    // cease to be) the first byte of CRLF.
    let end = start - usize::from(old.as_str()[..start].ends_with('\r'));
    let prefix = offsets.normalized_byte(end);
    let next = normalize(text.as_str());
    if next.normalized_byte(end) != prefix
        || !session.rebind_unread_tail(next.text.into_owned(), prefix)
    {
        return false;
    }
    *old = text.clone();
    *offsets = next.offsets;
    true
}

pub(crate) struct LrParseJob {
    text: Text,
    offsets: Option<NormalizedOffsets>,
    session: RecoveringSession,
    startup_error: Option<ParseError>,
    node_types: NodeTypes,
    language: NativeLanguage,
    cutoff: usize,
    in_flight: bool,
}

impl LrParseJob {
    pub(in crate::language) fn new(
        text: Text,
        parser: &'static Parser,
        language: NativeLanguage,
        node_types: NodeTypes,
        raw: bool,
    ) -> Self {
        let session = match language {
            NativeLanguage::Json => RecoveringSession::new_json,
            NativeLanguage::Cpp | NativeLanguage::LezerGrammar | NativeLanguage::Rust => {
                RecoveringSession::new_lezer
            }
            _ => unreachable!("grammar does not use a context-free LR viewport job"),
        };
        Self::with_session(
            text,
            language,
            node_types,
            (!raw).then_some(true),
            |input| session(parser.raw(), input),
        )
    }

    pub(in crate::language) fn new_projected_lezer(
        text: Text,
        parser: &'static Parser,
        language: NativeLanguage,
        node_types: NodeTypes,
        strict: bool,
        lone_cr_breaks: bool,
    ) -> Self {
        Self::with_session(text, language, node_types, Some(lone_cr_breaks), |input| {
            RecoveringSession::new_tracked_lezer(parser.raw(), input, strict)
        })
    }

    pub(in crate::language) fn new_json(
        text: Text,
        parser: &'static Parser,
        node_types: NodeTypes,
        strict: bool,
        lone_cr_breaks: bool,
    ) -> Self {
        Self::with_session(
            text,
            NativeLanguage::Json,
            node_types,
            Some(lone_cr_breaks),
            |input| {
                if strict {
                    RecoveringSession::new_json_strict(parser.raw(), input)
                } else {
                    RecoveringSession::new_json(parser.raw(), input)
                }
            },
        )
    }

    pub(in crate::language) fn new_contextual(
        text: Text,
        parser: &'static Parser,
        language: NativeLanguage,
        node_types: NodeTypes,
        lone_cr_breaks: Option<bool>,
        strict: bool,
    ) -> Self {
        Self::with_session(text, language, node_types, lone_cr_breaks, |input| {
            RecoveringSession::new_contextual(parser.raw(), input, strict, lone_cr_breaks.is_some())
        })
    }

    pub(in crate::language) fn rejected(
        text: Text,
        language: NativeLanguage,
        node_types: NodeTypes,
        error: ParseError,
    ) -> Self {
        Self {
            text,
            offsets: None,
            session: RecoveringSession::closed(),
            startup_error: Some(error),
            node_types,
            language,
            cutoff: 0,
            in_flight: false,
        }
    }

    fn with_session(
        text: Text,
        language: NativeLanguage,
        node_types: NodeTypes,
        lone_cr_breaks: Option<bool>,
        session: impl FnOnce(String) -> RecoveringSession,
    ) -> Self {
        let (input, offsets) = if let Some(lone_cr_breaks) = lone_cr_breaks {
            let projected = NormalizedInput::with_lone_cr_breaks(text.as_str(), lone_cr_breaks);
            (projected.text.into_owned(), Some(projected.offsets))
        } else {
            (text.as_str().to_owned(), None)
        };
        Self {
            text,
            offsets,
            session: session(input),
            startup_error: None,
            node_types,
            language,
            cutoff: 0,
            in_flight: false,
        }
    }

    pub(crate) fn rebind_unread_editor_tail(
        &mut self,
        text: &Text,
        changes: &ChangeDesc,
        lone_cr_breaks: bool,
    ) -> bool {
        let Some(offsets) = &mut self.offsets else {
            return false;
        };
        rebind_normalized_tail(
            &mut self.session,
            &mut self.text,
            offsets,
            text,
            changes,
            |source| NormalizedInput::with_lone_cr_breaks(source, lone_cr_breaks),
        )
    }

    pub(crate) fn with_completed_prefix(mut self) -> Self {
        self.session.enable_completed_prefix();
        self
    }

    pub(crate) fn completed_prefix(&self) -> Option<usize> {
        Some(
            self.offsets
                .as_ref()?
                .original_byte(self.session.completed_prefix()?),
        )
    }

    pub(crate) fn cutoff_after(&self, start: usize, units: usize) -> Option<usize> {
        let offsets = self.offsets.as_ref()?;
        let start = self.adjusted_cutoff(start);
        self.session
            .cutoff_after(offsets.normalized_byte(start), units)
            .map(|end| offsets.original_byte(end))
    }

    /// Raw coverage of unfinished work, excluding token overrun from a stage.
    pub(crate) fn in_flight_progress(&self) -> Option<usize> {
        if !self.in_flight {
            return None;
        }
        let position = self.session.position()?;
        Some(
            self.offsets
                .as_ref()
                .map_or(position, |offsets| offsets.original_byte(position)),
        )
    }

    pub(crate) fn advance(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<LrParseStep, ParseError> {
        let cutoff = self.adjusted_cutoff(upto);
        assert!(
            cutoff >= self.cutoff,
            "cannot lower the cutoff of an LR job"
        );
        self.cutoff = cutoff;
        self.advance_at(cutoff, rounds)
    }

    pub(crate) fn advance_viewport(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<LrParseStep, ParseError> {
        self.advance_at(self.adjusted_cutoff(upto), rounds)
    }

    fn adjusted_cutoff(&self, upto: usize) -> usize {
        let mut cutoff = upto.min(self.text.len());
        while !self.text.is_char_boundary(cutoff) {
            cutoff += 1;
        }
        if self.offsets.is_some() && splits_crlf(self.text.as_str(), cutoff) {
            cutoff += 1;
        }
        cutoff
    }

    fn advance_at(&mut self, cutoff: usize, rounds: usize) -> Result<LrParseStep, ParseError> {
        if let Some(error) = self.startup_error.take() {
            return Err(error);
        }
        let offsets = self.offsets.as_ref();
        let stop = offsets.map_or(cutoff, |offsets| offsets.normalized_byte(cutoff));
        let original_byte = |at| offsets.map_or(at, |offsets| offsets.original_byte(at));
        let advance = self
            .session
            .advance(stop, rounds)
            .map_err(|error| error.map_offset(original_byte))?;
        if advance.output.is_some() {
            self.in_flight = false;
        } else if advance.rounds != 0 {
            self.in_flight = true;
        }
        let mut output_work = advance.output_work;
        let output = advance.output.map(|(mut tree, complete)| {
            let mapped_endpoints = if offsets.is_some() {
                tree.project_glr_ranges(original_byte)
            } else {
                0
            };
            output_work += mapped_endpoints;
            let mut tree = SyntaxTree::from_raw(tree);
            if self.language == NativeLanguage::Yaml {
                crate::language::yaml::move_leading_comments(&mut tree);
                // The YAML job always projects two endpoints per node. Count
                // another visit for adjusting the tree's comment links.
                output_work += mapped_endpoints / 2;
            }
            LrParseOutput {
                tree: tree.with_node_types(self.language, self.node_types.clone()),
                parsed_to: if complete { self.text.len() } else { cutoff },
                complete,
                language: self.language,
            }
        });
        Ok(LrParseStep {
            rounds: advance.rounds,
            output_work,
            output,
        })
    }
}
