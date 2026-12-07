use crate::{ChangeDesc, Text, language_data::NativeLanguage};

use super::{
    super::lezer::{
        LrParseOutput, LrParseStep, LrUnitParseJob, ParseError, SyntaxTree,
        byte_fragments::{ByteFragments, Geometry},
        session::RecoveringSession,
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
    input: Input,
    session: RecoveringSession,
    node_types: WastNodeTypes,
    policy: WastLinePolicy,
    in_flight: bool,
}

enum Input {
    Owned(Geometry),
    Viewport(Box<ByteFragments>),
}

impl Input {
    fn geometry(&self) -> &Geometry {
        match self {
            Self::Owned(geometry) => geometry,
            Self::Viewport(physical) => &physical.geometry,
        }
    }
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

/// A WAST publication with configured node-type rows and original UTF-8 ranges.
/// Only viewport jobs also return a physical tree for fragment reuse.
#[derive(Debug)]
pub struct WastParseOutput {
    pub tree: SyntaxTree,
    /// The viewport's physical donor tree, in normalized UTF-16 coordinates.
    /// The named tree above uses original bytes. Owned jobs do not retain donors.
    pub fragment_tree_utf16: Option<Box<codemirror_syntax::SyntaxTree>>,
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
        let (geometry, units) = Geometry::new(&text, policy);
        let mut session = RecoveringSession::new_wast_units(PARSER.raw(), units, strict);
        session.track_fragment_objects();
        Self {
            text,
            input: Input::Owned(geometry),
            session,
            node_types,
            policy,
            in_flight: false,
        }
    }

    pub(crate) fn viewport(
        text: Text,
        node_types: WastNodeTypes,
        strict: bool,
        policy: WastLinePolicy,
    ) -> Self {
        let (physical, session) =
            ByteFragments::new(NativeLanguage::Wast, &PARSER, &text, strict, policy);
        Self {
            text,
            input: Input::Viewport(Box::new(physical)),
            session,
            node_types,
            policy,
            in_flight: false,
        }
    }

    pub(crate) fn rebind_tail(&mut self, text: &Text, changes: &ChangeDesc) -> bool {
        match &mut self.input {
            Input::Viewport(physical) => {
                if !physical.rebind(&mut self.session, text, changes) {
                    return false;
                }
                self.in_flight = false;
            }
            Input::Owned(old) => {
                let Some((first, _)) = changes.changed_ranges().next() else {
                    return false;
                };
                // An adjacent edit can join or split a stored CRLF pair.
                let end =
                    first.start - usize::from(self.text.as_str()[..first.start].ends_with('\r'));
                let (next, units) = Geometry::new(text, self.policy);
                let prefix = old.unit(end);
                if prefix != next.unit(end) || !self.session.rebind_unread_unit_tail(units, prefix)
                {
                    return false;
                }
                *old = next;
            }
        }
        self.text = text.clone();
        true
    }

    /// Add normalized UTF-16 units to a raw byte position and map back to
    /// raw bytes. Return `None` at or beyond EOF or after the session ends.
    pub(crate) fn cutoff_after(&self, start: usize, units: usize) -> Option<usize> {
        (start < self.text.len() && self.session.position().is_some())
            .then(|| self.input.geometry().cutoff(self.round_up(start), units))
    }

    /// Raw byte coverage of unfinished work, not token overrun from a stage.
    pub(crate) fn in_flight_progress(&self) -> Option<usize> {
        if !self.in_flight {
            return None;
        }
        Some(self.input.geometry().byte(self.session.position()?))
    }

    pub(crate) fn can_rebind_complete(&self) -> bool {
        matches!(&self.input, Input::Viewport(p) if !p.fragments.is_empty())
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
        if let Input::Viewport(physical) = &mut self.input {
            physical.resume_stage(&mut self.session, &self.text);
        }
        let geometry = self.input.geometry();
        // A deleted astral character can take two unit rounds. A byte
        // publication cannot end between the halves of that character.
        let astral = self
            .text
            .as_str()
            .as_bytes()
            .get(upto)
            .is_some_and(|&b| b >= 0xf0);
        let advance = self
            .session
            .advance(geometry.unit(upto) + usize::from(astral), rounds)
            .map_err(|error| error.map_offset(|at| geometry.byte(at)))?;
        if advance.output.is_some() {
            self.in_flight = false;
        } else if advance.rounds != 0 {
            self.in_flight = true;
        }
        let mut output_work = advance.output_work;
        let output = advance.output.map(|(mut tree, complete)| {
            output_work += 2 * tree.node_count();
            let projected = tree.projected_byte_view(|at| self.input.geometry().byte(at));
            let fragment_tree_utf16 = match &mut self.input {
                Input::Viewport(physical) => {
                    physical.record(&tree, complete);
                    Some(Box::new(tree))
                }
                Input::Owned(_) => None,
            };
            let parsed_to = if complete { self.text.len() } else { upto };
            WastParseOutput {
                tree: SyntaxTree::from_raw(projected).with_node_types(
                    crate::language_data::NativeLanguage::Wast,
                    self.node_types.0.clone(),
                ),
                fragment_tree_utf16,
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
pub struct WastUnitParseJob(pub(super) LrUnitParseJob);

impl WastUnitParseJob {
    pub(crate) fn with_config(source: Vec<u16>, rows: WastNodeTypes, strict: bool) -> Self {
        Self(LrUnitParseJob::new(
            source,
            rows.0,
            NativeLanguage::Wast,
            |source| {
                let mut session = RecoveringSession::new_wast_units(PARSER.raw(), source, strict);
                session.track_fragment_objects();
                session
            },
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
