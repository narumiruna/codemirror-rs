use super::{Branch, Glr, ParseError, Parser, Recovery, Source, cold_tape::Tape};
use crate::{SyntaxTree, tree::cold::wast::Cursor};
use std::ops::Range;

impl Parser {
    pub(crate) fn is_wast_physical(&self) -> bool {
        self.packed_unit_output
            && self.eof == 13
            && self.names.len() == 12
            && self.names[3].as_ref() == "Module"
            && self.names[6].as_ref() == "App"
            && self.context_tracker.is_none()
            && self.specializers.iter().all(|s| s.is_context_free())
            && self
                .tokenizers
                .iter()
                .all(|t| matches!(t, crate::Tokenizer::Internal(_)))
    }
    // Strict indentation contexts with identity reuse retain their physical
    // hashes. Verify the preceding selected line for these donors.
    pub(crate) fn tracks_indent_fragments(&self) -> bool {
        self.fragment_lookbehind == crate::grammar::FragmentLookbehind::Line
            && self.context_tracker.as_ref().is_some_and(|t| {
                t.deterministic
                    && t.cold_hash.is_some()
                    && !t.token_cache_ignores_context
                    && t.reuse.is_none()
            })
    }
    pub(super) fn tracks_shift_context(&self) -> bool {
        self.tracks_indent_fragments() || self.stock_go_context()
    }
    pub(super) fn supports_physical_fragments(&self) -> bool {
        self.is_wast_physical()
            || self.stock_go_context()
            || (self.forward_unit_fragments
                && (self.context_tracker.is_none() || self.tracks_indent_fragments())
                && self.specializers.iter().all(|s| s.is_context_free())
                && self
                    .tokenizers
                    .iter()
                    .all(|t| !matches!(t, crate::Tokenizer::External(h) if !h.deterministic)))
            || (self.xml_recovery_profile
                && self.packed_unit_output
                && self.context_tracker.as_ref().is_some_and(|tracker| {
                    tracker.deterministic
                        && tracker.token_cache_ignores_context
                        && tracker.reuse.is_some()
                }))
    }

    /// Parse a verified forward-reading grammar. Ranges are old and new UTF-16
    /// coordinates; the cursor checks parser identity, unchanged units and cuts.
    #[doc(hidden)]
    pub fn parse_forward_unit_fragments<'a>(
        &self,
        input: &[u16],
        strict: bool,
        gaps: impl Iterator<Item = (&'a SyntaxTree, Range<usize>, Range<usize>)>,
        open_edges: [bool; 2],
    ) -> Result<SyntaxTree, ParseError> {
        assert!(self.forward_unit_fragments && self.supports_physical_fragments());
        let mut parse =
            Glr::with_source(self, Source::Units(input.into()), self.lr_unit_mode(strict));
        parse.enable_cold_strict_lr();
        if let Some(tape) = &mut parse.cold_tape {
            tape.wast_capture = true;
            parse.track_physical_history();
        }
        let input = crate::tree::cold::wast::UnitView::new(parse.tokens.input_source())
            .expect("unit input");
        let cursor = Cursor::mapped_with_edges(self, &input, gaps, open_edges);
        parse.install_physical(cursor);
        parse.drive()
    }

    /// Parse an XML or WAST mount with range-relative physical fragments.
    /// Errors retain absolute input offsets. Verify the old units and range
    /// selection before accepting any subtree at an LR goto.
    #[doc(hidden)]
    pub fn parse_mounted_unit_ranges<'a>(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        strict: bool,
        gaps: impl Iterator<Item = (crate::TreeFragment<'a>, [bool; 2])>,
    ) -> Result<SyntaxTree, ParseError> {
        let mode = if self.is_wast_physical() {
            self.wast_unit_mode(strict)
        } else {
            assert!(self.xml_recovery_profile);
            self.lr_unit_mode(strict)
        };
        self.parse_unit_ranges(source, ranges, mode, false, |parse| {
            parse.enable_cold_strict_lr();
            if let Some(tape) = &mut parse.cold_tape {
                tape.wast_capture = true;
                parse.track_physical_history();
            }
            let input = crate::tree::cold::wast::UnitView::new(parse.tokens.input_source())
                .expect("unit mount");
            parse.install_physical(Cursor::mounted(self, &input, gaps));
        })
    }

    pub(in crate::parse) fn warm_wast_units(
        &self,
        source: &[u16],
        strict: bool,
        fragments: &[crate::TreeFragment<'_>],
    ) -> Option<Result<SyntaxTree, ParseError>> {
        if !fragments.iter().any(|f| f.tree.has_fragment_objects()) {
            return None;
        }
        let mut parse = Glr::with_source(
            self,
            Source::Units(source.into()),
            self.wast_unit_mode(strict),
        );
        parse.enable_cold_strict_units();
        parse
            .select_physical(
                fragments
                    .iter()
                    .map(|f| (f.tree, f.old_range.clone(), f.new_range.clone())),
            )
            .then(|| parse.drive())
    }
}
impl Glr<'_, '_> {
    pub(super) fn track_physical_history(&mut self) {
        if self.parser.tracks_fragment_history()
            || self.parser.is_wast_physical()
            || self.parser.stock_go_context()
        {
            self.tree.physical_lookahead.get_or_insert_with(Vec::new);
        }
        // Even a forward-only tokenizer can extend lookahead twice without
        // emitting an intervening node (for example in a nested Rust comment).
        self.tree.track_local_markers =
            self.parser.forward_unit_fragments || self.parser.tracks_shift_context();
        if self.parser.tracks_shift_context() {
            let tracker = self.parser.context_tracker.as_ref().unwrap();
            self.tree
                .track_indent(tracker.cold_hash.as_ref().unwrap()(&tracker.start));
        }
        // A long XML list can force a recovery reduction before the next
        // stage. Otherwise its repeat boundaries differ on the following edit.
        if self.parser.xml_recovery_profile && self.mode == super::GlrMode::Recovering {
            self.large_reductions
                .get_or_insert_with(super::LargeReductions::default);
        }
    }

    pub(super) fn select_physical<'a>(
        &mut self,
        gaps: impl Iterator<Item = (&'a SyntaxTree, Range<usize>, Range<usize>)>,
    ) -> bool {
        let Some(input) = crate::tree::cold::wast::UnitView::new(self.tokens.input_source()) else {
            return false;
        };
        let cursor = Cursor::mapped(self.parser, &input, gaps);
        self.install_physical(cursor)
    }

    pub(super) fn install_physical(&mut self, cursor: Option<Cursor>) -> bool {
        let Some(tape) = &mut self.cold_tape else {
            return false;
        };
        if !self.parser.supports_physical_fragments() {
            return false;
        }
        self.wast_cursor = cursor;
        tape.wast_old = None;
        if let Some(c) = &mut self.wast_cursor {
            c.allow_recovered = ((self.parser.xml_recovery_profile
                || self.parser.forward_unit_fragments
                || self.parser.stock_go_context())
                && self.mode == super::GlrMode::Recovering)
                || self.mode == super::GlrMode::WastRecovering;
            tape.wast_capture = true;
            tape.wast_old = Some(c.cache.clone());
            self.track_physical_history();
            true
        } else {
            false
        }
    }
}
pub(super) fn step(
    cursor: &mut Cursor,
    recovery: &mut Recovery<'_, '_>,
    branch: &mut Branch,
    tape: Option<&mut Tape<'_>>,
) -> Result<bool, ParseError> {
    let parser = recovery.parser;
    let work = recovery.work;
    let s = &mut branch.stack;
    let last_end = match tape.as_deref() {
        Some(tape) if !tape.has_history() => tape.last_end(),
        // After a repair the ordinary tape can be absent. Consult this
        // branch's output, not a record from a discarded sibling.
        _ if parser.forward_unit_fragments && branch.records != 0 => recovery
            .tree
            .last_root(s.roots)
            .map(|id| recovery.tree.node_end(id)),
        _ => None,
    };
    let after = (s.reduce_pos < s.pos && last_end.is_some_and(|end| end <= s.reduce_pos))
        .then_some(s.reduce_pos);
    let hash = parser
        .context_tracker
        .as_ref()
        .filter(|_| parser.tracks_indent_fragments())
        .and_then(|t| Some(t.cold_hash.as_ref()?(s.context.as_ref()?)));
    let Some(hit) = cursor.take(s.pos, after, work, |term, expected_hash| {
        if hash.is_some_and(|h| h != expected_hash) {
            return Ok(None);
        }
        parser.strict_goto(s.state(), term, s.pos, work)
    })?
    else {
        return Ok(false);
    };
    let start = hit.span.start;
    let end = hit.span.end;
    s.push_action(hit.state, start, work)?;
    cursor
        .cache
        .copy_native(&hit, recovery.tree, &mut s.roots, work)?;
    if let Some(tape) = tape {
        tape.reuse_on_head(&mut s.tape_head, start, end, hit.id, work)?;
    }
    s.pos = end;
    s.reduce_pos = end;
    s.update_context(
        parser,
        parser
            .context_tracker
            .as_ref()
            .and_then(|t| t.reuse.as_deref()),
        hit.term,
        start,
        work,
        recovery.tokens,
    )?;
    branch.skipped_records = 0;
    branch.records += 1;
    branch.idle = parser.progress_budget(s.frames.len());
    Ok(true)
}
