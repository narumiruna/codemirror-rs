use crate::{ChangeDesc, Text, language_data::NativeLanguage};

use super::{
    super::{
        lezer::{
            LrParseOutput, LrParseStep, LrUnitParseJob, ParseError, SyntaxTree,
            rebind_normalized_tail, session::RecoveringSession,
        },
        line_projection::{NormalizedInput, NormalizedOffsets},
    },
    WastLinePolicy, WastNodeTypes,
    parser::PARSER,
};

#[cfg(test)]
mod tests;

/// An owned, cold WAST parse of one editor text snapshot.
///
/// This job does not publish output or supply edit checkpoints. It returns
/// native recovery errors without the synchronous WAST parser's strict-first
/// path or local fallback. It does not replace the configured language API.
pub struct WastParseJob {
    text: Text,
    offsets: NormalizedOffsets,
    session: RecoveringSession,
    node_types: WastNodeTypes,
    policy: WastLinePolicy,
    in_flight: bool,
}

/// Result and work counts for one call to [`WastParseJob::advance`].
#[derive(Debug)]
pub struct WastParseStep {
    /// Number of live position rounds run in this call.
    pub rounds: usize,
    /// Work units spent on output, separate from live rounds. Includes staged
    /// branch selection, fork and closure, traversal and copying, or EOF
    /// finalization; also counts one unit per projected byte endpoint.
    pub output_work: usize,
    /// An owned result for the caller to keep or publish. No result means
    /// more rounds are needed, or the job has already ended.
    pub output: Option<WastParseOutput>,
}

/// A WAST tree with node-type rows and original UTF-8 ranges. The tree has
/// no incremental edit state.
#[derive(Debug)]
pub struct WastParseOutput {
    pub tree: SyntaxTree,
    /// Prefix coverage to publish. A token can take the root past this byte.
    pub parsed_to: usize,
    /// True only after the live parse has finished at real EOF.
    pub complete: bool,
}

impl WastParseJob {
    /// Normalize and index the input once, before the first work call. This
    /// setup can scan and copy the entire document.
    pub fn new(text: Text) -> Self {
        Self::configured(text, WastNodeTypes::stock(), false, WastLinePolicy::Default)
    }

    pub(crate) fn configured(
        text: Text,
        node_types: WastNodeTypes,
        strict: bool,
        policy: WastLinePolicy,
    ) -> Self {
        let NormalizedInput {
            text: normalized,
            offsets,
        } = policy.input(&text);
        let start = if strict {
            RecoveringSession::new_wast_strict
        } else {
            RecoveringSession::new_wast
        };
        let session = start(PARSER.raw(), normalized.into_owned());
        Self {
            text,
            offsets,
            session,
            node_types,
            policy,
            in_flight: false,
        }
    }

    pub(crate) fn rebind_tail(&mut self, text: &Text, changes: &ChangeDesc) -> bool {
        let policy = self.policy;
        rebind_normalized_tail(
            &mut self.session,
            &mut self.text,
            &mut self.offsets,
            text,
            changes,
            |source| policy.input(source),
        )
    }

    /// Add normalized UTF-16 units to a raw byte position and map back to
    /// raw bytes. Return `None` at or beyond EOF or after the session ends.
    pub(crate) fn cutoff_after(&self, start: usize, units: usize) -> Option<usize> {
        let start = self.offsets.normalized_byte(self.round_up(start));
        self.session
            .cutoff_after(start, units)
            .map(|end| self.offsets.original_byte(end))
    }

    /// Raw byte coverage of unfinished work, not token overrun from a stage.
    pub(crate) fn in_flight_progress(&self) -> Option<usize> {
        if !self.in_flight {
            return None;
        }
        Some(self.offsets.original_byte(self.session.position()?))
    }

    fn round_up(&self, upto: usize) -> usize {
        let mut upto = upto.min(self.text.len());
        while !self.text.is_char_boundary(upto) {
            upto += 1;
        }
        upto + usize::from(self.text.splits_raw_crlf(upto))
    }

    /// Parse through `upto` in at most `rounds` live position rounds. Clamp
    /// `upto` to EOF and round up within a UTF-8 scalar or CRLF pair. Tokens
    /// can cross the cutoff. A round can scan a long token under the native
    /// work limit.
    ///
    /// A zero round budget can still materialize a reached cutoff. Staging
    /// uses a separate copy of the remaining work budget and leaves the live
    /// frontier unchanged, even on a staging error. An error from a live
    /// round or EOF finalization ends the job. Error offsets use raw bytes.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<WastParseStep, ParseError> {
        let upto = self.round_up(upto);
        let original_byte = |at| self.offsets.original_byte(at);
        let advance = self
            .session
            .advance(self.offsets.normalized_byte(upto), rounds)
            .map_err(|error| error.map_offset(original_byte))?;
        if advance.output.is_some() {
            self.in_flight = false;
        } else if advance.rounds != 0 {
            self.in_flight = true;
        }
        let mut output_work = advance.output_work;
        let output = advance.output.map(|(mut tree, complete)| {
            output_work += tree.project_glr_ranges(original_byte);
            let parsed_to = if complete { self.text.len() } else { upto };
            WastParseOutput {
                tree: SyntaxTree::from_raw(tree).with_node_types(
                    crate::language_data::NativeLanguage::Wast,
                    self.node_types.0.clone(),
                ),
                parsed_to,
                complete,
            }
        });
        Ok(WastParseStep {
            rounds: advance.rounds,
            output_work,
            output,
        })
    }
}

/// A caller-driven WAST parse over raw UTF-16 code units. The job does not
/// publish syntax or save completed checkpoints.
pub struct WastUnitParseJob(LrUnitParseJob);

impl WastUnitParseJob {
    pub(crate) fn with_config(source: Vec<u16>, rows: WastNodeTypes, strict: bool) -> Self {
        Self(LrUnitParseJob::new(
            source,
            rows.0,
            NativeLanguage::Wast,
            |source| RecoveringSession::new_wast_units(PARSER.raw(), source, strict),
        ))
    }

    /// Run at most `rounds` live position rounds and stage the cutoff when
    /// reached. Cutoffs, ranges, and errors count exact units. A token can
    /// extend past the cutoff. Staging uses a separate work budget and leaves
    /// live work unchanged. A live error ends the job. `upto` is clamped to EOF.
    ///
    /// # Panics
    /// Panics if the clamped cutoff is below a previous request.
    pub fn advance(&mut self, upto: usize, rounds: usize) -> Result<LrParseStep, ParseError> {
        self.0.advance(upto, rounds)
    }

    pub(super) fn advance_viewport(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<LrParseStep, ParseError> {
        self.0.advance_viewport(upto, rounds)
    }

    pub(super) fn advance_prefix(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<LrParseOutput>, ParseError> {
        self.0.advance_prefix(upto, rounds)
    }

    pub(super) fn stage_exhausted(
        &mut self,
        step: &mut LrParseStep,
        covered: usize,
    ) -> Result<(), ParseError> {
        self.0.stage_exhausted(step, covered)
    }

    pub(super) fn is_live(&self) -> bool {
        self.0.is_live()
    }

    /// Keep the live frontier only when the claimed unchanged prefix matches
    /// in exact units and contains all observed input. The prefix length must
    /// be before EOF in both inputs. Rejection leaves the old job unchanged.
    pub fn rebind_unread_tail(&mut self, source: Vec<u16>, unchanged_prefix: usize) -> bool {
        self.0.rebind_unread_tail(source, unchanged_prefix)
    }
}
