//! The parser and all donors stay in normalized UTF-16 coordinates. Map
//! only the caller's viewport, edit gaps, and the published named node view.
use super::{
    Parser, UnitIndex,
    session::{PhysicalFragments, RecoveringSession},
};
use crate::{
    ChangeDesc, Text,
    language::{editor_line_policy::EditorLinePolicy, line_projection::NormalizedOffsets},
};

pub(in crate::language) struct Geometry {
    index: UnitIndex,
    offsets: NormalizedOffsets,
    len: usize,
}
impl Geometry {
    pub(in crate::language) fn new(text: &Text, policy: EditorLinePolicy) -> (Self, Vec<u16>) {
        let input = policy.input(text);
        let (index, units) = UnitIndex::new(&input.text);
        (
            Self {
                index,
                offsets: input.offsets,
                len: units.len(),
            },
            units,
        )
    }
    pub(in crate::language) fn unit(&self, byte: usize) -> usize {
        self.index
            .unit_at_boundary(self.offsets.normalized_byte(byte))
    }
    pub(in crate::language) fn byte(&self, at: usize) -> usize {
        self.offsets.original_byte(self.index.byte_at(at))
    }
    pub(in crate::language) fn cutoff(&self, start: usize, n: usize) -> usize {
        let at = self.unit(start).saturating_add(n).min(self.len);
        let byte = self.byte(at);
        if self.unit(byte) < at {
            self.byte(at + 1)
        } else {
            byte
        }
    }
}
pub(in crate::language) struct ByteFragments {
    language: crate::language_data::NativeLanguage,
    parser: &'static Parser,
    strict: bool,
    policy: EditorLinePolicy,
    pub(in crate::language) geometry: Geometry,
    pub(in crate::language) fragments: PhysicalFragments,
    staged: bool,
}
impl ByteFragments {
    pub(in crate::language) fn new(
        language: crate::language_data::NativeLanguage,
        parser: &'static Parser,
        text: &Text,
        strict: bool,
        policy: EditorLinePolicy,
    ) -> (Self, RecoveringSession) {
        let (geometry, units) = Geometry::new(text, policy);
        let f = Self {
            language,
            parser,
            strict,
            policy,
            geometry,
            fragments: PhysicalFragments::default(),
            staged: false,
        };
        let (session, _) = f.session(units);
        (f, session)
    }
    fn session(&self, units: Vec<u16>) -> (RecoveringSession, bool) {
        use crate::language_data::NativeLanguage;
        let start = match self.language {
            NativeLanguage::Java | NativeLanguage::LezerGrammar => RecoveringSession::new_dfa_units,
            NativeLanguage::Wast => RecoveringSession::new_wast_units,
            NativeLanguage::Xml | NativeLanguage::Rust => RecoveringSession::new_lr_units,
            _ => unreachable!("grammar has no physical byte viewport"),
        };
        let mut s = start(self.parser.raw(), units, self.strict);
        s.track_fragment_objects();
        let selected = s.use_physical_fragments(&self.fragments);
        (s, selected)
    }
    pub(in crate::language) fn record(
        &mut self,
        tree: &codemirror_syntax::SyntaxTree,
        complete: bool,
    ) {
        self.fragments = self.fragments.add_tree(tree);
        self.staged = !complete;
    }
    pub(in crate::language) fn resume_stage(
        &mut self,
        session: &mut RecoveringSession,
        text: &Text,
    ) {
        if !std::mem::take(&mut self.staged) || self.fragments.is_empty() {
            return;
        }
        let (job, selected) = self.session(self.policy.input(text).text.encode_utf16().collect());
        if selected {
            *session = job;
        }
    }
    pub(in crate::language) fn rebind(
        &mut self,
        session: &mut RecoveringSession,
        text: &Text,
        changes: &ChangeDesc,
    ) -> bool {
        let (geometry, units) = Geometry::new(text, self.policy);
        let gap_pairs = changes.gaps().filter_map(|(a, b)| {
            // A neighboring edit can join or split CRLF. An unchanged byte
            // at that edge need not denote an unchanged projected unit.
            let gap = &text.as_str()[b.clone()];
            let left = usize::from(b.start != 0 && gap.starts_with('\n'));
            let right = usize::from(b.end != text.len() && gap.ends_with('\r'));
            (gap.len() > left + right).then(|| {
                (
                    self.geometry.unit(a.start + left)..self.geometry.unit(a.end - right),
                    geometry.unit(b.start + left)..geometry.unit(b.end - right),
                )
            })
        });
        let fragments = self
            .fragments
            .apply_changes(gap_pairs, self.geometry.len, geometry.len);
        // A retained live parse validates all its reads. Otherwise the new
        // parse must verify every candidate from the mapped fragment list.
        let first = changes.changed_ranges().next().map(|(r, _)| r.start);
        let prefix = first.map(|p| self.geometry.unit(p).min(geometry.unit(p)));
        let next = Self {
            geometry,
            fragments,
            staged: false,
            ..*self
        };
        let prefer_live = !self.staged && session.position().is_some();
        let mut kept = prefer_live
            && prefix.is_some_and(|p| session.rebind_unread_unit_tail(units.clone(), p));
        let mut cold = None;
        if !kept && !next.fragments.is_empty() {
            let (candidate, selected) = next.session(units.clone());
            if selected {
                *session = candidate;
                kept = true;
            } else {
                cold = Some(candidate);
            }
        }
        if !kept
            && !prefer_live
            && let Some(p) = prefix
        {
            kept = session.rebind_unread_unit_tail(units, p);
        }
        // A mapped fragment can survive applyChanges but contain no safe
        // standalone object. Stock still starts this pass at the mapped
        // coverage, not at a second initial cutoff. No old parser steps or
        // objects are reused. An empty fragment list takes the bootstrap path.
        if !kept && let Some(candidate) = cold {
            *session = candidate;
            kept = true;
        }
        if kept {
            *self = next;
        }
        kept
    }
}
