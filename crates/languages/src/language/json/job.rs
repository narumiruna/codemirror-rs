use std::{ops::Range, sync::LazyLock};

use codemirror_syntax::session::PhysicalFragments;

use crate::{Text, language_data::NativeLanguage, utf16};

use super::{
    super::lezer::{
        LrParseJob, NodeTypes, ParseError, PrefixBudget, SyntaxTree,
        session::{Advance, RecoveringSession},
    },
    lr::{PARSER, stock_node_types},
};

pub use super::super::lezer::{LrParseOutput as JsonParseOutput, LrParseStep as JsonParseStep};

/// An owned, bounded JSON parse job. It does not
/// publish output, retain edit checkpoints, or fall back to another parser.
pub struct JsonParseJob(pub(crate) LrParseJob);

impl JsonParseJob {
    /// Project LF, CRLF, and CR to one logical line break. Setup can scan and
    /// copy the entire text. Output ranges use the original bytes.
    pub fn new(text: Text) -> Self {
        Self::with_config(text, stock_node_types().clone(), false, true)
    }

    /// Parse the original bytes without editor line normalization.
    pub fn new_raw(text: Text) -> Self {
        Self(LrParseJob::new(
            text,
            &PARSER,
            NativeLanguage::Json,
            stock_node_types().clone(),
            true,
        ))
    }

    pub(crate) fn with_config(
        text: Text,
        node_types: NodeTypes,
        strict: bool,
        lone_cr_breaks: bool,
    ) -> Self {
        Self(LrParseJob::new_json(
            text,
            &PARSER,
            node_types,
            strict,
            lone_cr_breaks,
        ))
    }

    /// Run at most `rounds` live position rounds through `upto`, in original
    /// UTF-8 bytes. Clamp to EOF and round up inside a scalar or projected
    /// CRLF. One round can scan a whole token.
    ///
    /// A zero budget can still build output for a reached cutoff. Staging
    /// uses a separate budget and does not change the live frontier. A live
    /// error ends the job.
    ///
    /// # Panics
    /// Panics if the adjusted cutoff is lower than a previous request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<JsonParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }
}

/// An owned, bounded JSON job for a lossless UTF-16 document.
/// An unfinished job can retain its live frontier across an unread tail edit.
/// A completed job can restart at a saved prefix. A staged tree is separate
/// from the live parse and does not publish itself.
pub struct JsonUnitParseJob {
    session: RecoveringSession,
    rows: NodeTypes,
    origin: usize,
    length: usize,
    cutoff: usize,
}

// Keep unit-job fragment policy separate from the byte parser and the
// native synchronous incremental API.
static UNIT_PARSER: LazyLock<codemirror_syntax::Parser> =
    LazyLock::new(codemirror_syntax::Parser::stock_json_fragment_parser);

impl crate::language::lezer::timed::TimedJob for JsonUnitParseJob {
    fn track(&mut self, fragments: &PhysicalFragments) {
        self.use_fragments(fragments);
    }

    fn position(&self) -> Option<usize> {
        self.position()
    }

    fn advance(&mut self, target: usize, rounds: usize) -> Result<JsonParseStep, ParseError> {
        self.advance_viewport(target, rounds)
    }
}

impl JsonUnitParseJob {
    /// Use the stock permissive parser. Each stored break becomes one LF.
    pub fn new(text: &utf16::Text) -> Self {
        Self::with_config(text.to_units(), stock_node_types().clone(), false)
    }

    pub(crate) fn with_config(units: Vec<u16>, rows: NodeTypes, strict: bool) -> Self {
        let length = units.len();
        Self {
            session: RecoveringSession::new_json_units(&UNIT_PARSER, units, strict),
            rows,
            origin: 0,
            length,
            cutoff: 0,
        }
    }

    pub(crate) fn with_ranges(
        source: Vec<u16>,
        ranges: &[Range<usize>],
        rows: NodeTypes,
        strict: bool,
    ) -> Result<Self, ParseError> {
        let session =
            RecoveringSession::new_json_unit_ranges(&UNIT_PARSER, source, ranges, strict)?;
        let origin = ranges.first().map_or(0, |range| range.start);
        let end = ranges.last().map_or(0, |range| range.end);
        Ok(Self {
            session,
            rows,
            origin,
            length: end - origin,
            cutoff: 0,
        })
    }

    /// Source position that corresponds to zero in output trees and cutoffs.
    pub fn origin(&self) -> usize {
        self.origin
    }

    /// Stage or finish the parse with at most `rounds` live position rounds.
    /// Cutoffs and tree ranges count units from [`Self::origin`], so a cutoff
    /// can split a surrogate pair or land in a gap. A token may go past it.
    /// Clamp beyond EOF. Errors use absolute source positions. Ordinary
    /// whole-input jobs use the direct UTF-16 parser's packed named tree at
    /// EOF if it preserves the original positions.
    ///
    /// # Panics
    /// Panics if the clamped cutoff is below an earlier request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<JsonParseStep, ParseError> {
        let cutoff = upto.min(self.length);
        assert!(cutoff >= self.cutoff, "cannot lower a JSON unit cutoff");
        self.cutoff = cutoff;
        self.advance_viewport(cutoff, rounds)
    }

    /// On a fresh job, retain physical Trees and TreeBuffers for later
    /// revisions. Use only verified donor ranges; coordinates are relative
    /// to the first included range. Return whether a fragment cursor was installed.
    pub fn use_fragments(&mut self, fragments: &PhysicalFragments) -> bool {
        self.session.use_json_fragment_objects(
            fragments,
            self.rows.iter().map(|row| row.id().key()),
            self.rows.clone(),
        )
    }

    pub(crate) fn use_mounted_fragments<'a>(
        &mut self,
        gaps: impl Iterator<Item = (codemirror_syntax::TreeFragment<'a>, [bool; 2])>,
    ) {
        self.session.use_json_mounted_objects(
            gaps,
            self.rows.iter().map(|row| row.id().key()),
            self.rows.clone(),
        );
    }

    pub(super) fn advance_viewport(
        &mut self,
        cutoff: usize,
        rounds: usize,
    ) -> Result<JsonParseStep, ParseError> {
        let step = self
            .session
            .advance(cutoff, rounds)
            .map_err(|error| error.map_offset(|position| position + self.origin))?;
        Ok(self.unit_step(cutoff, step))
    }

    pub(super) fn advance_exhausted_viewport(
        &mut self,
        cutoff: usize,
        rounds: usize,
        covered: usize,
    ) -> Result<JsonParseStep, ParseError> {
        let mut step = self.advance_viewport(cutoff, rounds)?;
        self.stage_exhausted(&mut step, covered)?;
        Ok(step)
    }

    pub(super) fn stage_exhausted(
        &mut self,
        step: &mut JsonParseStep,
        covered: usize,
    ) -> Result<(), ParseError> {
        if step.output.is_none()
            && step.rounds != 0
            && let Some(pos) = self.session.position().filter(|pos| *pos > covered)
        {
            // Like ParseContext.takeTree, use the position *before* closing as
            // coverage. A cutoff at that position can include its next token.
            // Charge the extra round to the normal parser Work cap, not the
            // wake quota. Native staging closes the resulting frontier.
            let staged = self.advance_viewport(pos, 1)?;
            step.output = staged.output;
            step.output_work = staged.output_work;
        }
        Ok(())
    }

    fn unit_step(&self, cutoff: usize, step: Advance) -> JsonParseStep {
        let language = NativeLanguage::Json;
        JsonParseStep {
            rounds: step.rounds,
            output_work: step.output_work,
            output: step.output.map(|(tree, complete)| JsonParseOutput {
                fragment_tree_utf16: None,
                tree: SyntaxTree::from_raw(tree)
                    .with_node_types(language, self.rows.clone())
                    .with_physical_rows(),
                parsed_to: if complete { self.length } else { cutoff },
                complete,
                language,
            }),
        }
    }

    pub(super) fn advance_prefix(
        &mut self,
        cutoff: usize,
        budget: &PrefixBudget,
    ) -> Result<Option<JsonParseOutput>, ParseError> {
        match budget.run(&mut self.session, cutoff) {
            Ok((cutoff, step)) => Ok(self.unit_step(cutoff, step).output),
            Err(error @ ParseError::UnexpectedToken { .. })
                if self.session.position().is_none() =>
            {
                Err(error.map_offset(|position| position + self.origin))
            }
            // A failed cutoff close leaves the live LR frontier intact. It
            // does not prove that the accepted input is invalid at EOF.
            Err(_) => Ok(None),
        }
    }

    pub(super) fn position(&self) -> Option<usize> {
        self.session.position()
    }

    /// The saved cutoff of a completed job, if it can seed a tail edit.
    pub fn completed_prefix(&self) -> Option<usize> {
        self.session.completed_prefix()
    }

    /// Rebind a job to a document with an edited tail. Retain the live
    /// frontier or restart it from a saved prefix. The new document must
    /// match the input observed by that frontier. A completed job must have
    /// staged a prefix before reaching EOF. Ranged jobs reject rebinding.
    /// On rejection, keep the old job.
    pub fn rebind_unread_tail(&mut self, text: &utf16::Text, changes: &utf16::ChangeDesc) -> bool {
        if changes.length() != self.length || changes.new_length() != text.len() {
            return false;
        }
        let Some((first, _)) = changes.changed_ranges().next() else {
            return false;
        };
        let saved = self.completed_prefix();
        if !self
            .session
            .rebind_unread_unit_tail(text.to_units(), first.start)
        {
            return false;
        }
        self.length = text.len();
        self.cutoff = saved.unwrap_or(self.cutoff.min(self.length));
        true
    }
}
