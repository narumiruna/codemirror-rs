use crate::{ChangeDesc, Text, language_data::NativeLanguage};

use super::{
    NodeTypes, ParseError, Parser, SyntaxTree,
    session::{Advance, RecoveringSession},
};
use crate::language::{
    editor_line_policy::EditorLinePolicy,
    line_projection::{NormalizedInput, NormalizedOffsets},
};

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

/// An owned tree with configured grammar rows in the parse job's coordinates.
#[derive(Debug)]
pub struct LrParseOutput {
    pub tree: SyntaxTree,
    /// Underlying normalized unit tree for a byte viewport that reuses
    /// physical fragments. Its positions and lookahead distances count units.
    pub fragment_tree_utf16: Option<Box<codemirror_syntax::SyntaxTree>>,
    /// The requested prefix coverage. A token can take the root past it.
    pub parsed_to: usize,
    /// True only after the live parse finishes at real EOF.
    pub complete: bool,
    pub(in crate::language) language: NativeLanguage,
}

impl LrParseOutput {
    pub fn language(&self) -> NativeLanguage {
        self.language
    }

    pub(crate) fn covers(&self, at: usize, len: usize) -> bool {
        self.parsed_to >= at && (at < len || self.complete)
    }
}

pub(crate) struct LrUnitParseJob {
    session: RecoveringSession,
    rows: NodeTypes,
    language: NativeLanguage,
    length: usize,
    cutoff: usize,
}

impl super::timed::TimedJob for LrUnitParseJob {
    fn track(&mut self, fragments: &super::session::PhysicalFragments) {
        self.session.track_fragment_objects();
        self.session.use_physical_fragments(fragments);
    }

    fn position(&self) -> Option<usize> {
        self.session.position()
    }

    fn advance(&mut self, target: usize, rounds: usize) -> Result<LrParseStep, ParseError> {
        self.advance_viewport(target, rounds)
    }
}

impl LrUnitParseJob {
    pub(crate) fn new(
        source: Vec<u16>,
        rows: NodeTypes,
        language: NativeLanguage,
        session: impl FnOnce(Vec<u16>) -> RecoveringSession,
    ) -> Self {
        let length = source.len();
        Self::with_session(session(source), length, rows, language)
    }

    pub(crate) fn with_session(
        session: RecoveringSession,
        length: usize,
        rows: NodeTypes,
        language: NativeLanguage,
    ) -> Self {
        Self {
            session,
            rows,
            language,
            length,
            cutoff: 0,
        }
    }

    pub(in crate::language) fn session(&mut self) -> &mut RecoveringSession {
        &mut self.session
    }

    pub(crate) fn unit_prefix(&self) -> Option<std::sync::Arc<super::session::UnitPrefix>> {
        self.session.unit_prefix().map(std::sync::Arc::new)
    }

    pub(in crate::language) fn use_unit_prefix(
        &mut self,
        prefix: &super::session::UnitPrefix,
        unchanged: usize,
    ) -> bool {
        self.session.use_unit_prefix(prefix, unchanged)
    }

    pub(crate) fn resume_published(
        &mut self,
        previous: Option<(
            &std::sync::Arc<super::session::UnitPrefix>,
            &crate::utf16::ChangeDesc,
        )>,
    ) -> Option<std::sync::Arc<super::session::UnitPrefix>> {
        let (prefix, changes) = previous?;
        let (first, _) = changes.changed_ranges().next()?;
        self.use_unit_prefix(prefix, first.start)
            .then(|| prefix.clone())
    }

    pub(crate) fn with_completed_prefix(mut self) -> Self {
        self.session.enable_completed_prefix();
        self
    }

    pub(crate) fn advance(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<LrParseStep, ParseError> {
        let cutoff = upto.min(self.length);
        assert!(cutoff >= self.cutoff, "cannot lower an LR unit cutoff");
        self.cutoff = cutoff;
        self.advance_viewport(cutoff, rounds)
    }

    pub(crate) fn is_live(&self) -> bool {
        self.session.position().is_some()
    }

    // A viewport can ask for a lower cutoff after unfinished work. It
    // keeps the live frontier but does not change the public job's cutoff.
    pub(crate) fn advance_viewport(
        &mut self,
        cutoff: usize,
        rounds: usize,
    ) -> Result<LrParseStep, ParseError> {
        let step = self.session.advance(cutoff, rounds)?;
        Ok(self.unit_step(cutoff, step))
    }

    pub(in crate::language) fn stage_current(&mut self) -> Result<Option<SyntaxTree>, ParseError> {
        let stage = self.session.stage_current()?;
        Ok(self
            .unit_step(self.session.position().unwrap_or(0), stage)
            .output
            .map(|o| o.tree))
    }

    pub(crate) fn stage_exhausted(
        &mut self,
        step: &mut LrParseStep,
        covered: usize,
    ) -> Result<(), ParseError> {
        if step.output.is_none()
            && step.rounds != 0
            && let Some(cutoff) = self.session.position().and_then(|pos| pos.checked_sub(1))
            && cutoff > covered
        {
            // The cutoff includes the token at that position. Close a copy
            // behind the frontier without advancing the live job.
            let staged = self.advance_viewport(cutoff, 0)?;
            step.output = staged.output;
            step.output_work = staged.output_work;
        }
        Ok(())
    }

    /// Only a live strict syntax error can reject a stock viewport prefix.
    /// An exhausted quota, a failed staged close, or a work limit cannot.
    pub(crate) fn advance_prefix(
        &mut self,
        cutoff: usize,
        rounds: usize,
    ) -> Result<Option<LrParseOutput>, ParseError> {
        let advance = if self.language == NativeLanguage::Rust {
            advance_until_stopping_token
        } else {
            advance_unit_prefix
        };
        let result = advance(&mut self.session, cutoff, rounds);
        self.prefix_output(result)
    }

    pub(in crate::language) fn advance_budget(
        &mut self,
        cutoff: usize,
        budget: &super::PrefixBudget,
    ) -> Result<Option<LrParseOutput>, ParseError> {
        if let super::PrefixBudget::Rounds(n) = budget {
            return self.advance_prefix(cutoff, *n);
        }
        let result = budget.run(&mut self.session, cutoff);
        self.prefix_output(result)
    }

    fn prefix_output(
        &self,
        result: Result<(usize, Advance), ParseError>,
    ) -> Result<Option<LrParseOutput>, ParseError> {
        match result {
            Ok((cutoff, step)) => Ok(self.unit_step(cutoff, step).output),
            // The live parser reports UnexpectedToken only without recovery.
            // A staged close can report it too, but leaves the frontier live.
            Err(error @ ParseError::UnexpectedToken { .. }) if !self.is_live() => Err(error),
            Err(_) => Ok(None),
        }
    }

    fn unit_step(&self, cutoff: usize, step: Advance) -> LrParseStep {
        let mut output_work = step.output_work;
        let output = step.output.map(|(tree, complete)| {
            let mut tree = SyntaxTree::from_raw(tree);
            if self.language == NativeLanguage::Yaml {
                crate::language::yaml::move_leading_comments(&mut tree);
                output_work += tree.raw().node_count();
            }
            LrParseOutput {
                tree: tree.with_node_types(self.language, self.rows.clone()),
                fragment_tree_utf16: None,
                parsed_to: if complete { self.length } else { cutoff },
                complete,
                language: self.language,
            }
        });
        LrParseStep {
            rounds: step.rounds,
            output_work,
            output,
        }
    }

    pub(crate) fn rebind_unread_tail(&mut self, source: Vec<u16>, unchanged_prefix: usize) -> bool {
        let length = source.len();
        if !self
            .session
            .rebind_unread_unit_tail(source, unchanged_prefix)
        {
            return false;
        }
        self.length = length;
        self.cutoff = self.cutoff.min(length);
        true
    }
}

/// Stage the target, or the last cutoff reached when the round quota runs out.
/// A cutoff includes the token at that position, so it must be strictly
/// before the live frontier. Staging uses a separate budget and no live rounds.
pub(in crate::language) fn advance_unit_prefix(
    session: &mut RecoveringSession,
    cutoff: usize,
    rounds: usize,
) -> Result<(usize, Advance), ParseError> {
    let step = session.advance(cutoff, rounds)?;
    if step.output.is_none()
        && let Some(reached) = session.position().and_then(|pos| pos.checked_sub(1))
    {
        let mut staged = session.advance(reached, 0)?;
        staged.rounds = step.rounds;
        return Ok((reached, staged));
    }
    Ok((cutoff, step))
}

pub(in crate::language) fn advance_until_stopping_token(
    session: &mut RecoveringSession,
    cutoff: usize,
    rounds: usize,
) -> Result<(usize, Advance), ParseError> {
    // Reserve the final round for the token at the stopping position, as
    // ParseContext.takeTree does after stopAt(parse.parsedPos). Subtracting
    // one from the next frontier can put coverage in the middle of a token.
    let step = session.advance(cutoff, rounds.saturating_sub(1))?;
    if step.output.is_none()
        && rounds != 0
        && let Some(pos) = session.position()
    {
        let reached = pos.min(cutoff);
        let mut staged = session.advance(reached, 1)?;
        staged.rounds += step.rounds;
        return Ok((reached, staged));
    }
    Ok((cutoff, step))
}

pub(in crate::language) fn rebind_normalized_tail(
    session: &mut RecoveringSession,
    old: &mut Text,
    offsets: &mut NormalizedOffsets,
    text: &Text,
    changes: &ChangeDesc,
    normalize: impl FnOnce(&Text) -> NormalizedInput<'_>,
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
    let next = normalize(text);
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
    go_input: Option<crate::language::go::ByteInput>,
    physical: Option<super::byte_fragments::ByteFragments>,
    projection: Option<(EditorLinePolicy, NormalizedOffsets)>,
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
            (!raw).then_some(EditorLinePolicy::Default),
            |input| session(parser.raw(), input),
        )
    }

    pub(in crate::language) fn new_projected_lezer(
        text: Text,
        parser: &'static Parser,
        language: NativeLanguage,
        node_types: NodeTypes,
        strict: bool,
        line_policy: EditorLinePolicy,
    ) -> Self {
        Self::with_session(text, language, node_types, Some(line_policy), |input| {
            RecoveringSession::new_tracked_lezer(parser.raw(), input, strict)
        })
    }

    pub(in crate::language) fn new_physical(
        text: Text,
        language: NativeLanguage,
        parser: &'static Parser,
        node_types: NodeTypes,
        strict: bool,
        policy: EditorLinePolicy,
    ) -> Self {
        let (physical, session) =
            super::byte_fragments::ByteFragments::new(language, parser, &text, strict, policy);
        Self {
            text,
            go_input: None,
            physical: Some(physical),
            projection: None,
            session,
            startup_error: None,
            node_types,
            language,
            cutoff: 0,
            in_flight: false,
        }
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
            Some(EditorLinePolicy::from_lone_cr_breaks(lone_cr_breaks)),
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
        if language == NativeLanguage::Go
            && let Some(policy) = lone_cr_breaks
            && let Some((go_input, session)) =
                crate::language::go::ByteInput::new(&text, policy, strict, None)
        {
            return Self {
                text,
                go_input: Some(go_input),
                physical: None,
                projection: None,
                session,
                startup_error: None,
                node_types,
                language,
                cutoff: 0,
                in_flight: false,
            };
        }
        Self::with_session(
            text,
            language,
            node_types,
            lone_cr_breaks.map(EditorLinePolicy::from_lone_cr_breaks),
            |input| {
                RecoveringSession::new_contextual(
                    parser.raw(),
                    input,
                    strict,
                    lone_cr_breaks.is_some(),
                )
            },
        )
    }

    pub(in crate::language) fn rejected(
        text: Text,
        language: NativeLanguage,
        node_types: NodeTypes,
        error: ParseError,
    ) -> Self {
        Self {
            text,
            go_input: None,
            physical: None,
            projection: None,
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
        line_policy: Option<EditorLinePolicy>,
        session: impl FnOnce(String) -> RecoveringSession,
    ) -> Self {
        let (input, projection) = if let Some(policy) = line_policy {
            let projected = policy.input(&text);
            (
                projected.text.into_owned(),
                Some((policy, projected.offsets)),
            )
        } else {
            (text.as_str().to_owned(), None)
        };
        Self {
            text,
            go_input: None,
            physical: None,
            projection,
            session: session(input),
            startup_error: None,
            node_types,
            language,
            cutoff: 0,
            in_flight: false,
        }
    }

    pub(crate) fn rebind_unread_editor_tail(&mut self, text: &Text, changes: &ChangeDesc) -> bool {
        if let Some(physical) = &mut self.physical {
            if !physical.rebind(&mut self.session, text, changes) {
                return false;
            }
            self.text = text.clone();
            self.in_flight = false;
            self.cutoff = 0;
            return true;
        }
        if let Some(go) = &mut self.go_input {
            if !go.rebind(&mut self.session, text, changes) {
                return false;
            }
            self.text = text.clone();
            self.in_flight = false;
            self.cutoff = 0;
            return true;
        }
        let Some((policy, offsets)) = &mut self.projection else {
            return false;
        };
        rebind_normalized_tail(
            &mut self.session,
            &mut self.text,
            offsets,
            text,
            changes,
            |source| policy.input(source),
        )
    }

    pub(crate) fn with_completed_prefix(mut self) -> Self {
        self.session.enable_completed_prefix();
        self
    }

    pub(crate) fn can_rebind_complete(&self) -> bool {
        self.completed_prefix().is_some()
            || !self.session.go_body_fragments().is_empty()
            || self
                .physical
                .as_ref()
                .is_some_and(|p| !p.fragments.is_empty())
    }

    fn offsets(&self) -> Option<&NormalizedOffsets> {
        self.projection.as_ref().map(|(_, offsets)| offsets)
    }

    pub(crate) fn completed_prefix(&self) -> Option<usize> {
        Some(if let Some(p) = &self.physical {
            p.geometry.byte(self.session.completed_prefix()?)
        } else {
            self.offsets()?
                .original_byte(self.session.completed_prefix()?)
        })
    }

    pub(crate) fn cutoff_after(&self, start: usize, units: usize) -> Option<usize> {
        let start = self.adjusted_cutoff(start);
        if let Some(p) = &self.physical {
            return Some(p.geometry.cutoff(start, units));
        }
        if let Some(go) = &self.go_input {
            return Some(go.cutoff_after(start, units));
        }
        let offsets = self.offsets()?;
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
        if let Some(p) = &self.physical {
            return Some(p.geometry.byte(position));
        }
        if let Some(go) = &self.go_input {
            return Some(go.byte(position));
        }
        Some(
            self.offsets()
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
        if (self.projection.is_some() || self.go_input.is_some() || self.physical.is_some())
            && self.text.splits_raw_crlf(cutoff)
        {
            cutoff += 1;
        }
        cutoff
    }

    fn advance_at(&mut self, cutoff: usize, rounds: usize) -> Result<LrParseStep, ParseError> {
        if let Some(error) = self.startup_error.take() {
            return Err(error);
        }
        let offsets = self.projection.as_ref().map(|(_, offsets)| offsets);
        let go = self.go_input.as_ref();
        if let Some(p) = &mut self.physical {
            p.resume_stage(&mut self.session, &self.text);
            let stop = p.geometry.unit(cutoff);
            let step = self
                .session
                .advance(stop, rounds)
                .map_err(|e| e.map_offset(|at| p.geometry.byte(at)))?;
            if step.output.is_some() {
                self.in_flight = false;
            } else if step.rounds != 0 {
                self.in_flight = true;
            }
            let mut output_work = step.output_work;
            let output = step.output.map(|(mut original, complete)| {
                p.record(&original, complete);
                output_work += 2 * original.node_count();
                let tree =
                    SyntaxTree::from_raw(original.projected_byte_view(|at| p.geometry.byte(at)));
                LrParseOutput {
                    tree: tree.with_node_types(self.language, self.node_types.clone()),
                    fragment_tree_utf16: Some(Box::new(original)),
                    parsed_to: if complete { self.text.len() } else { cutoff },
                    complete,
                    language: self.language,
                }
            });
            return Ok(LrParseStep {
                rounds: step.rounds,
                output_work,
                output,
            });
        }
        let stop = go.map_or_else(
            || offsets.map_or(cutoff, |o| o.normalized_byte(cutoff)),
            |g| g.unit(cutoff),
        );
        let original_byte = |at| {
            go.map_or_else(
                || offsets.map_or(at, |o| o.original_byte(at)),
                |g| g.byte(at),
            )
        };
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
            let mapped_endpoints = if go.is_some() {
                tree.project_go_body_bytes(original_byte);
                2 * tree.node_count()
            } else if offsets.is_some() {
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
                fragment_tree_utf16: None,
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
