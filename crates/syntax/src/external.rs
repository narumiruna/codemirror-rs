use std::{
    borrow::Cow,
    cell::{Cell, OnceCell},
    collections::HashMap,
    fmt,
    sync::Arc,
};

use super::{LocalTokenGroup, ParseError, StackView, parse::Work, tokenize::ReadExtent};

mod ranged;
pub(super) use ranged::RangedUnits;

/// One slot in the grammar's tokenizer list. State masks index this list.
#[derive(Clone, Debug)]
pub enum Tokenizer {
    /// A group ID in the shared DFA.
    Internal(u8),
    /// An independent DFA and optional fallback token from `@local tokens`.
    Local(LocalTokenGroup),
    External(ExternalTokenizer),
}

impl From<u8> for Tokenizer {
    fn from(group: u8) -> Self {
        Self::Internal(group)
    }
}

/// Options for an external tokenizer. All are false by default.
#[derive(Clone, Copy, Debug, Default)]
pub struct ExternalOptions {
    /// Always scan again. Set this if the tokenizer or its specializer uses
    /// stack information other than the input position and context value.
    pub contextual: bool,
    /// Run even if a higher-priority tokenizer returned a main token without
    /// a new action.
    pub fallback: bool,
    /// Add actions but do not set the main token or prevent other scans.
    pub extend: bool,
}

type Scan = dyn Fn(&mut TokenInput<'_>, &StackView<'_>) -> Result<Option<ExternalToken>, ParseError>
    + Send
    + Sync;

/// A Rust callback for an `@external tokens` declaration.
#[derive(Clone)]
pub struct ExternalTokenizer {
    pub(super) options: ExternalOptions,
    pub(super) scan: Arc<Scan>,
    pub(super) deterministic: bool,
}

impl ExternalTokenizer {
    /// Return `Ok(None)` when no token matches. Each scan starts at the stack's
    /// input position. Propagate errors from input and stack methods with `?`.
    /// The parser meters these methods, not arbitrary work in trusted callbacks.
    /// This constructor does not opt in to incremental checkpoints.
    pub fn new(
        options: ExternalOptions,
        scan: impl Fn(&mut TokenInput<'_>, &StackView<'_>) -> Result<Option<ExternalToken>, ParseError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            options,
            scan: Arc::new(scan),
            deterministic: false,
        }
    }

    /// Opt in to strict LR prefix checkpoints. A resumed parse can omit calls
    /// in the verified prefix. Use only a pure function of the cursor, stack
    /// values, and fixed, immutable configuration (for example, a dialect).
    /// Read document text only through `TokenInput`. Do not use mutable state,
    /// object identity, or side effects. Propagate all input and stack errors.
    /// Set [`ExternalOptions::contextual`] when using LR state or stack probes.
    /// This contract is not checked by Rust and does not change token caching.
    pub fn new_deterministic(
        options: ExternalOptions,
        scan: impl Fn(&mut TokenInput<'_>, &StackView<'_>) -> Result<Option<ExternalToken>, ParseError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            deterministic: true,
            ..Self::new(options, scan)
        }
    }
}

impl fmt::Debug for ExternalTokenizer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExternalTokenizer")
            .field("options", &self.options)
            .field("deterministic", &self.deterministic)
            .finish_non_exhaustive()
    }
}

/// A token from an external scan. It starts at the scan's initial position.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExternalToken {
    pub term: u16,
    /// UTF-16 end position in the cursor's coordinates. It must be in bounds.
    /// With UTF-8 input, it must also be on a scalar boundary.
    pub end: usize,
}

/// A result from a grammar's specialization table or callback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Specialization {
    /// Replace the original token's term.
    Replace(u16),
    /// Try this term first, then the original term. Both have the same span.
    Extend(u16),
}

type Specialize =
    dyn Fn(&str, &StackView<'_>) -> Result<Option<Specialization>, ParseError> + Send + Sync;

struct SpecializationTable {
    bytes: HashMap<Box<str>, Specialization>,
    units: HashMap<Box<[u16]>, Specialization>,
}

#[derive(Clone)]
enum SpecializerKind {
    ContextFree(Arc<SpecializationTable>),
    Match {
        bytes: fn(&str) -> bool,
        units: fn(&[u16]) -> bool,
        result: Specialization,
    },
    Callback(Arc<Specialize>),
}

/// A handler for one base term: a context-free text match or an external hook.
/// The first handler for the term that returns a result wins.
#[derive(Clone)]
pub struct Specializer {
    pub(super) term: u16,
    kind: SpecializerKind,
}

impl Specializer {
    /// A handler sees the matched text and the read-only stack at scan time.
    /// The result is cached with its tokenizer by position, mask, and context
    /// (using context equality instead of a hash). Only use LR stack probes
    /// when the term comes from an external tokenizer set to contextual.
    /// The parser meters lexeme size and stack probes, not arbitrary callback work.
    pub fn new(
        term: u16,
        get: impl Fn(&str, &StackView<'_>) -> Result<Option<Specialization>, ParseError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            term,
            kind: SpecializerKind::Callback(Arc::new(get)),
        }
    }

    /// Copy an exact-text specialization table. For duplicate keys, the last
    /// entry wins. Parser construction checks the base and result terms.
    /// Unlike callbacks, this table is eligible for incremental checkpoints
    /// because its results depend only on the token text. A direct UTF-16
    /// parse matches the same keys in their UTF-16 encoding.
    pub fn context_free(term: u16, entries: &[(&str, Specialization)]) -> Self {
        let mut bytes = HashMap::with_capacity(entries.len());
        let mut units = HashMap::with_capacity(entries.len());
        for &(text, result) in entries {
            bytes.insert(text.into(), result);
            units.insert(text.encode_utf16().collect(), result);
        }
        Self {
            term,
            kind: SpecializerKind::ContextFree(Arc::new(SpecializationTable { bytes, units })),
        }
    }

    /// Return a fixed result when the complete lexeme matches. Each predicate
    /// sees the parser's original encoding. In particular, the unit predicate
    /// must handle unpaired surrogates and must not decode the lexeme lossily.
    /// Use pure predicates with the same result on equivalent text. Their
    /// results can be cached and reused across strict prefix checkpoints.
    pub fn context_free_match(
        term: u16,
        result: Specialization,
        bytes: fn(&str) -> bool,
        units: fn(&[u16]) -> bool,
    ) -> Self {
        Self {
            term,
            kind: SpecializerKind::Match {
                bytes,
                units,
                result,
            },
        }
    }

    pub(super) fn is_context_free(&self) -> bool {
        !matches!(self.kind, SpecializerKind::Callback(_))
    }

    pub(super) fn result_terms_valid(&self, valid: impl Fn(u16) -> bool) -> bool {
        let valid_result = |result| match result {
            Specialization::Replace(term) | Specialization::Extend(term) => valid(term),
        };
        match &self.kind {
            SpecializerKind::ContextFree(table) => table.bytes.values().copied().all(valid_result),
            SpecializerKind::Match { result, .. } => valid_result(*result),
            SpecializerKind::Callback(_) => true,
        }
    }

    pub(super) fn get(
        &self,
        text: &str,
        stack: &StackView<'_>,
    ) -> Result<Option<Specialization>, ParseError> {
        match &self.kind {
            SpecializerKind::ContextFree(table) => Ok(table.bytes.get(text).copied()),
            SpecializerKind::Match { bytes, result, .. } => Ok(bytes(text).then_some(*result)),
            SpecializerKind::Callback(get) => get(text, stack),
        }
    }

    pub(super) fn get_utf16(&self, text: &[u16]) -> Option<Specialization> {
        match &self.kind {
            SpecializerKind::ContextFree(table) => table.units.get(text).copied(),
            SpecializerKind::Match { units, result, .. } => units(text).then_some(*result),
            SpecializerKind::Callback(_) => {
                unreachable!("unit parsing requires context-free specialization")
            }
        }
    }
}

impl fmt::Debug for Specializer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Specializer")
            .field("term", &self.term)
            .field("context_free", &self.is_context_free())
            .finish_non_exhaustive()
    }
}

/// An external scanner's cursor. Positions and relative offsets count UTF-16
/// code units, as in Lezer. A cursor can inspect either half of a surrogate
/// pair. Only with exact unit input can a token end between them. With ranges,
/// positions count from the first range and include gaps, but relative offsets
/// count only selected units.
pub struct TokenInput<'a> {
    text: &'a Input<'a>,
    pos: usize,
    start: usize,
    work: &'a Work,
    reads: Option<&'a Cell<ReadExtent>>,
    lookahead: Option<&'a Cell<usize>>,
}

impl<'a> TokenInput<'a> {
    pub(super) fn track_lookahead(&mut self, lookahead: &'a Cell<usize>) {
        lookahead.set(self.pos + 1);
        self.lookahead = Some(lookahead);
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    /// Distance from this cursor to the shifted stack position, in UTF-16 units.
    /// An inserted token at or before this cursor has zero width.
    #[doc(hidden)]
    pub fn shifted_units(&self, stack: &StackView<'_>) -> usize {
        self.text
            .utf16_offset(stack.byte_offset())
            .saturating_sub(self.pos)
    }

    /// Whether the cursor reads selected ranges instead of the whole input.
    #[doc(hidden)]
    pub fn is_ranged(&self) -> bool {
        matches!(self.text.source, Source::Ranged(_))
    }

    /// Read a code unit relative to the cursor. `None` means out of bounds.
    pub fn peek(&self, offset: isize) -> Result<Option<u16>, ParseError> {
        self.work.spend(self.start, 1)?;
        Ok(self.relative(offset, false).and_then(|pos| self.read(pos)))
    }

    /// Move forward by up to `units` code units and read the new unit.
    pub fn advance(&mut self, units: usize) -> Result<Option<u16>, ParseError> {
        self.work.spend(self.start, 1)?;
        self.pos = match &self.text.source {
            Source::Ranged(input) => isize::try_from(units)
                .ok()
                .and_then(|offset| input.relative(self.pos, offset, false))
                .unwrap_or(input.len()),
            _ => self.pos.saturating_add(units).min(self.text.len()),
        };
        Ok(self.read(self.pos))
    }

    fn relative(&self, offset: isize, token_end: bool) -> Option<usize> {
        match &self.text.source {
            Source::Ranged(input) => input.relative(self.pos, offset, token_end),
            _ => self.pos.checked_add_signed(offset),
        }
    }

    fn read(&self, pos: usize) -> Option<u16> {
        let unit = self.text.unit(pos);
        // Peek outside the input and advance to EOF do not extend Lezer's
        // tokenizer observation. Checkpoints must still depend on EOF.
        if unit.is_some()
            && let Some(lookahead) = self.lookahead
        {
            lookahead.set(lookahead.get().max(pos + 1));
        }
        if self.reads.is_some() {
            // An in-bounds read proves the cursor did not clamp at EOF.
            // It also covers bytes skipped by advance and the entire scalar
            // when the callback reads only one half of a surrogate pair.
            let end = if unit.is_some() {
                self.text.unit_byte_end(pos)
            } else {
                self.text.source().len()
            };
            ReadExtent::observe(self.reads, end, unit.is_none());
        }
        unit
    }

    /// Make a token that ends at the current cursor position.
    pub fn token(&self, term: u16) -> ExternalToken {
        ExternalToken {
            term,
            end: self.pos,
        }
    }

    /// Make a token with an end relative to the cursor, without moving it.
    /// A positive offset that lands on a seam ends before the gap; a negative
    /// offset ends at the selected unit after the gap. A zero offset uses
    /// the current position. The parser checks the end against the scan start.
    pub fn token_at_offset(&self, term: u16, offset: isize) -> Result<ExternalToken, ParseError> {
        let end = self
            .relative(offset, true)
            .filter(|&end| end <= self.text.len());
        // A deterministic hook may inspect this result without returning the
        // token. A positive bounds check still depends on the source length.
        if offset > 0 && self.reads.is_some() {
            match end {
                Some(end) => {
                    ReadExtent::observe(self.reads, self.text.unit_byte_end(end - 1), false)
                }
                None => ReadExtent::observe(self.reads, self.text.source().len(), true),
            }
        }
        let end = end.ok_or(ParseError::InvalidTokenEnd {
            offset: self.start,
            end: self.pos.saturating_add_signed(offset),
        })?;
        Ok(ExternalToken { term, end })
    }
}

pub(super) enum Source<'a> {
    Bytes(Cow<'a, str>),
    Units(Cow<'a, [u16]>),
    Ranged(RangedUnits<'a>),
}

impl Source<'_> {
    pub(super) fn borrow(&self) -> Source<'_> {
        match self {
            Self::Bytes(text) => Source::Bytes(Cow::Borrowed(text)),
            Self::Units(units) => Source::Units(Cow::Borrowed(units)),
            Self::Ranged(input) => Source::Ranged(input.borrow()),
        }
    }

    pub(super) fn shares_prefix(&self, other: &Self, end: usize) -> bool {
        match (self, other) {
            (Self::Bytes(a), Self::Bytes(b)) => {
                a.get(..end).is_some_and(|a| b.get(..end) == Some(a))
            }
            (Self::Units(a), Self::Units(b)) => {
                a.get(..end).is_some_and(|a| b.get(..end) == Some(a))
            }
            _ => false,
        }
    }

    pub(super) fn copy_prefix(&self, end: usize, max_bytes: usize) -> Option<Source<'static>> {
        match self {
            Self::Bytes(text) if end <= max_bytes => {
                Some(Source::Bytes(Cow::Owned(text.get(..end)?.to_owned())))
            }
            Self::Units(units) if end <= max_bytes / size_of::<u16>() => {
                Some(Source::Units(Cow::Owned(units.get(..end)?.to_owned())))
            }
            _ => None,
        }
    }

    pub(super) fn len(&self) -> usize {
        match self {
            Self::Bytes(text) => text.len(),
            Self::Units(units) => units.len(),
            Self::Ranged(input) => input.len(),
        }
    }

    pub(super) fn lexical_start(&self, start: usize) -> usize {
        match self {
            Self::Ranged(input) => input.clip(start),
            _ => start,
        }
    }

    /// End of the next native scalar or exact code unit. A native
    /// supplementary scalar needs a second, virtual recovery step.
    pub(super) fn next_step(&self, start: usize) -> (usize, bool) {
        match self {
            Self::Bytes(text) => {
                let ch = text[start..].chars().next().expect("not at EOF");
                (start + ch.len_utf8(), ch.len_utf16() == 2)
            }
            // Recovery advances the stack by one unit, not to the next range.
            Self::Units(_) | Self::Ranged(_) => (start + 1, false),
        }
    }
}

/// Index UTF-16 input once per parse. ASCII and exact units need no index.
pub(super) struct Input<'a> {
    source: Source<'a>,
    utf16: OnceCell<Option<Utf16Index>>,
}

struct Utf16Index {
    units: Vec<u16>,
    offsets: Vec<usize>,
}

impl<'a> Input<'a> {
    pub(super) fn new(source: Source<'a>) -> Self {
        Self {
            source,
            utf16: OnceCell::new(),
        }
    }

    pub(super) fn source(&self) -> &Source<'a> {
        &self.source
    }

    pub(super) fn prepare(&self) {
        self.index();
    }

    fn index(&self) -> Option<&Utf16Index> {
        self.utf16
            .get_or_init(|| {
                let Source::Bytes(text) = &self.source else {
                    return None;
                };
                (!text.is_ascii()).then(|| {
                    let mut units = Vec::new();
                    let mut offsets = Vec::new();
                    for (byte, ch) in text.char_indices() {
                        for &mut unit in ch.encode_utf16(&mut [0; 2]) {
                            units.push(unit);
                            // Both halves of a surrogate pair have the same byte start.
                            offsets.push(byte);
                        }
                    }
                    offsets.push(text.len());
                    Utf16Index { units, offsets }
                })
            })
            .as_ref()
    }

    pub(super) fn cursor<'b>(
        &'b self,
        start: usize,
        work: &'b Work,
        reads: Option<&'b Cell<ReadExtent>>,
    ) -> TokenInput<'b> {
        TokenInput {
            text: self,
            pos: self.utf16_offset(self.source.lexical_start(start)),
            start,
            work,
            reads,
            lookahead: None,
        }
    }

    pub(super) fn utf16_offset(&self, byte: usize) -> usize {
        self.index().map_or(byte, |Utf16Index { offsets, .. }| {
            offsets.partition_point(|&offset| offset < byte)
        })
    }

    /// Byte end of the scalar that contains an in-bounds UTF-16 unit.
    fn unit_byte_end(&self, pos: usize) -> usize {
        self.index().map_or(pos + 1, |Utf16Index { offsets, .. }| {
            let next = offsets[pos + 1];
            if next == offsets[pos] {
                offsets[pos + 2]
            } else {
                next
            }
        })
    }

    pub(super) fn byte_end(&self, end: usize) -> Option<usize> {
        if let Some(Utf16Index { offsets, .. }) = self.index() {
            let &byte = offsets.get(end)?;
            (end == 0 || offsets[end - 1] != byte).then_some(byte)
        } else {
            (end <= self.source.len()).then_some(end)
        }
    }

    pub(super) fn token_end(&self, end: usize) -> Option<usize> {
        match &self.source {
            Source::Ranged(input) => input.is_end(end).then_some(end),
            _ => self.byte_end(end),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.index()
            .map_or(self.source.len(), |index| index.units.len())
    }

    fn unit(&self, pos: usize) -> Option<u16> {
        if let Some(Utf16Index { units, .. }) = self.index() {
            units.get(pos).copied()
        } else {
            match &self.source {
                Source::Bytes(text) => text.as_bytes().get(pos).copied().map(u16::from),
                Source::Units(units) => units.get(pos).copied(),
                Source::Ranged(input) => input.unit(pos),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{RangedUnits, Source, Specialization::*, Specializer, Work};
    use std::borrow::Cow;

    #[test]
    fn unused_positive_token_end_probes_track_bytes_and_eof() {
        let input = super::Input::new(Source::Bytes(Cow::Borrowed("x😀z")));
        let work = Work::for_test(10);
        let reads = std::cell::Cell::new(super::ReadExtent::default());
        let cursor = input.cursor(0, &work, Some(&reads));
        assert!(cursor.token_at_offset(1, 2).is_ok());
        assert_eq!(reads.get().end, "x😀".len());
        assert!(!reads.get().eof);
        assert!(cursor.token_at_offset(1, 5).is_err());
        assert!(reads.get().eof);
    }

    #[test]
    fn ranged_cursor_distinguishes_units_and_token_ends_at_seams() {
        let units = [0, 0xd800, 0, 0xdc00, 0, 0, 5, 6, 0];
        let ranges = [1..2, 3..4, 6..8];
        let ranged = RangedUnits::new(Cow::Borrowed(&units), &ranges).unwrap();
        let input = super::Input::new(Source::Ranged(ranged));
        let work = Work::for_test(32);
        let mut cursor = input.cursor(0, &work, None);
        assert_eq!(cursor.peek(0).unwrap(), Some(0xd800));
        assert_eq!(cursor.peek(1).unwrap(), Some(0xdc00));
        assert_eq!(cursor.peek(2).unwrap(), Some(5));
        assert_eq!(cursor.peek(isize::MIN).unwrap(), None);
        assert_eq!(cursor.token_at_offset(1, 1).unwrap().end, 1);
        assert_eq!(cursor.token_at_offset(1, 2).unwrap().end, 3);
        assert_eq!(cursor.advance(2).unwrap(), Some(5));
        assert_eq!(cursor.position(), 5);
        assert_eq!(cursor.peek(-1).unwrap(), Some(0xdc00));
        assert_eq!(cursor.peek(-2).unwrap(), Some(0xd800));
        assert_eq!(cursor.token_at_offset(1, -1).unwrap().end, 2);
        assert_eq!(cursor.token_at_offset(1, 0).unwrap().end, 5);
        assert_eq!(cursor.token_at_offset(1, 2).unwrap().end, 7);
        assert!(cursor.token_at_offset(1, 3).is_err());
        assert_eq!(cursor.advance(usize::MAX).unwrap(), None);
        assert_eq!(cursor.position(), 7);
        assert_eq!(cursor.peek(-1).unwrap(), Some(6));
        assert_eq!(input.cursor(3, &work, None).position(), 5);
        assert_eq!(input.token_end(3), Some(3));
        assert_eq!(input.token_end(4), None);
    }

    #[test]
    fn specialization_predicate_matches_exact_utf16_units() {
        let matcher = Specializer::context_free_match(
            0,
            Replace(7),
            |text| text == "�",
            |units| units == [0xfffd],
        );
        assert!(matcher.is_context_free());
        assert!(matcher.result_terms_valid(|term| term == 7));
        assert!(!matcher.result_terms_valid(|term| term != 7));
        assert_eq!(matcher.get_utf16(&[0xfffd]), Some(Replace(7)));
        assert_eq!(matcher.get_utf16(&[0xd800]), None);
        assert_eq!(matcher.get_utf16(&[0xdc00]), None);
    }

    #[test]
    fn specialization_matches_exact_utf16_keys() {
        let table = Specializer::context_free(
            0,
            &[("�", Replace(1)), ("é😀", Extend(2)), ("�", Replace(3))],
        );
        assert_eq!(table.get_utf16(&[0xfffd]), Some(Replace(3)));
        assert_eq!(table.get_utf16(&[0xd800]), None);
        assert_eq!(table.get_utf16(&[0xdc00]), None);
        assert_eq!(table.get_utf16(&[0xe9, 0xd83d, 0xde00]), Some(Extend(2)));
        assert_eq!(table.get_utf16(&[0xe9, 0xd83d]), None);
    }
}
