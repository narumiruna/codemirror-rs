use std::{borrow::Cow, cell::Cell, sync::Arc};

use super::{
    Action, GrammarError, ParseError, Parser, Specialization, StackView, State, TokenInput,
    Tokenizer,
    context::Context,
    decode_table,
    external::{Input, RangedUnits, Source},
    parse::{ReductionGotos, Work},
};

const END: u16 = u16::MAX;
pub(super) const LOOKAHEAD_MARGIN: usize = 25;

/// The data for a generated `LocalTokenGroup(data, precTable, elseToken)`.
#[derive(Clone, Debug)]
pub struct LocalTokenGroup {
    pub(super) data: Arc<[u16]>,
    precedence: Arc<[u16]>,
    else_token: Option<u16>,
}

impl LocalTokenGroup {
    /// Decode the combined DFA and precedence list. `prec_table` is the
    /// word offset that separates them. The parser checks the DFA and term IDs
    /// when it loads the group with [`Parser::deserialize_with_hooks`].
    pub fn new(
        data: &str,
        prec_table: usize,
        else_token: Option<u16>,
    ) -> Result<Self, GrammarError> {
        let data = decode_table("local token data", data).map_err(GrammarError::Tables)?;
        Self::from_words(&data, prec_table, else_token)
    }

    pub(super) fn from_words(
        data: &[u16],
        prec_table: usize,
        else_token: Option<u16>,
    ) -> Result<Self, GrammarError> {
        let invalid = |offset| GrammarError::InvalidLocalTokenPrecedence { offset };
        let Some((dfa, tail)) = data.split_at_checked(prec_table) else {
            return Err(invalid(prec_table));
        };
        let Some((&END, terms)) = tail.split_last() else {
            return Err(invalid(data.len()));
        };
        if let Some(end) = terms.iter().position(|&term| term == END) {
            return Err(invalid(prec_table + end));
        }
        let max_term = terms.iter().copied().max().unwrap_or(0);
        Ok(Self {
            data: dfa.into(),
            precedence: precedence(data, prec_table, max_term)
                .map_err(invalid)?
                .into(),
            else_token,
        })
    }

    pub(super) fn validate(&self, valid_token: impl Fn(u16) -> bool) -> Result<(), GrammarError> {
        if self.else_token.is_some_and(|term| !valid_token(term)) {
            return Err(GrammarError::InvalidMetadata("local elseToken"));
        }
        if self
            .precedence
            .iter()
            .enumerate()
            .any(|(term, &rank)| rank != END && !valid_token(term as u16))
        {
            return Err(GrammarError::InvalidLocalTokenPrecedence {
                offset: self.data.len(),
            });
        }
        validate(&self.data, valid_token)
            .map_err(|offset| GrammarError::InvalidLocalTokenData { offset })
    }
}

/// A token starts at the current byte position and ends at `end`.
#[derive(Clone, Copy)]
pub(super) struct Token {
    pub(super) term: u16,
    pub(super) end: usize,
}

struct Row<'a> {
    mask: u16,
    accepts: &'a [[u16; 2]],
    edges: &'a [[u16; 3]],
}

impl<'a> Row<'a> {
    fn read(data: &'a [u16], at: usize) -> Option<Self> {
        let &[mask, accept_end, edge_count] = data.get(at..)?.first_chunk()?;
        let accept_end = usize::from(accept_end);
        let (accepts, accept_tail) = data.get(at + 3..accept_end)?.as_chunks();
        let (edges, _) = data.get(accept_end..)?.as_chunks();
        if !accept_tail.is_empty() {
            return None;
        }
        Some(Self {
            mask,
            accepts,
            edges: edges.get(..usize::from(edge_count))?,
        })
    }

    fn words(&self) -> usize {
        3 + self.accepts.len() * 2 + self.edges.len() * 3
    }

    fn edge(&self, unit: Option<u16>) -> Option<usize> {
        let (edges, eof) = if let Some((&[END, END, target], edges)) = self.edges.split_last() {
            (edges, Some(usize::from(target)))
        } else {
            (self.edges, None)
        };
        let Some(unit) = unit else { return eof };
        let after = edges.partition_point(|edge| edge[0] <= unit);
        let &[_, to, target] = edges.get(after.checked_sub(1)?)?;
        (to == 0 || unit < to).then_some(usize::from(target))
    }
}

pub(super) fn validate(data: &[u16], valid_term: impl Fn(u16) -> bool) -> Result<(), usize> {
    if data.is_empty() || data.len() > usize::from(END) + 1 {
        return Err(0);
    }
    let mut starts = vec![false; data.len()];
    let mut pos = 0;
    while pos < data.len() {
        starts[pos] = true;
        let row = Row::read(data, pos).ok_or(pos)?;
        for &[term, mask] in row.accepts {
            if !valid_term(term) || mask == 0 || mask & !row.mask != 0 {
                return Err(pos);
            }
        }
        let mut previous_end = 0;
        for (i, &[from, to, _]) in row.edges.iter().enumerate() {
            if from == END && to == END && i + 1 == row.edges.len() {
                break;
            }
            let end = if to == 0 { 0x10000 } else { u32::from(to) };
            let from = u32::from(from);
            if previous_end > from || from >= end {
                return Err(pos);
            }
            previous_end = end;
        }
        pos += row.words();
    }
    for (pos, _) in starts.iter().enumerate().filter(|&(_, &start)| start) {
        let row = Row::read(data, pos).expect("validated DFA row");
        if row
            .edges
            .iter()
            .any(|edge| starts.get(usize::from(edge[2])) != Some(&true))
        {
            return Err(pos);
        }
    }
    Ok(())
}

pub(super) fn precedence(data: &[u16], start: usize, max_term: u16) -> Result<Box<[u16]>, usize> {
    let mut ranks = vec![END; usize::from(max_term) + 1];
    let mut next_rank = 0;
    for (offset, &term) in data.get(start..).ok_or(start)?.iter().enumerate() {
        if term == END {
            return Ok(ranks.into());
        }
        let slot = ranks.get_mut(usize::from(term)).ok_or(start + offset)?;
        // Published tables can repeat a term. Lezer's findOffset uses the
        // first occurrence. Rank distinct terms to keep the rank below END.
        if *slot == END {
            *slot = next_rank;
            next_rank += 1;
        }
    }
    Err(data.len())
}

#[derive(Clone)]
struct Cached {
    start: usize,
    mask: u32,
    context: Option<Context>,
    scan: TokenScan,
}

#[derive(Clone, Copy)]
struct TokenScan {
    token: Option<(Token, Option<u16>)>,
    lookahead: usize,
}

// One explicit table match, not a token or a candidate list. The terminal can
// match different input spans, and earlier tokenizers can add candidates.
type ActionKey = (u32, u32, u16);

#[derive(Clone, Copy)]
struct SingleActionEntry {
    key: ActionKey,
    action: Action,
}

const SINGLE_ACTION_SLOTS: usize = 64;

#[derive(Clone)]
enum SingleActionMemo {
    Disabled,
    Indexed(Box<[Option<SingleActionEntry>; SINGLE_ACTION_SLOTS]>),
}

impl SingleActionMemo {
    fn slot(&mut self, (actions, skip, term): ActionKey) -> Option<&mut Option<SingleActionEntry>> {
        match self {
            Self::Disabled => None,
            Self::Indexed(entries) => {
                let hash = actions.wrapping_mul(31) ^ skip.wrapping_mul(17) ^ u32::from(term);
                Some(&mut entries[hash as usize & (entries.len() - 1)])
            }
        }
    }
}

pub(super) type Candidate = (Action, Token);

pub(super) struct ActionScan {
    pub(super) main: Option<Token>,
    pub(super) lookahead: usize,
}

#[derive(Clone, Copy)]
pub(super) enum ActionLimit {
    Deterministic,
    Split(usize),
}

/// Cumulative input dependency for a deterministic checkpoint.
#[derive(Clone, Copy, Default)]
pub(super) struct ReadExtent {
    pub(super) end: usize,
    pub(super) eof: bool,
}

impl ReadExtent {
    pub(super) fn observe(reads: Option<&Cell<Self>>, end: usize, eof: bool) {
        if let Some(reads) = reads {
            let old = reads.get();
            reads.set(Self {
                end: old.end.max(end),
                eof: old.eof || eof,
            });
        }
    }
}

const WAST_STRING_BODY: usize = 50;
const WAST_BLOCK_OPEN: usize = 282;
const WAST_BLOCK_BODY: usize = 290;
const WAST_BLOCK_SEMICOLON: usize = 308;
const WAST_BLOCK_LOW_SURROGATE: usize = 337;

#[derive(Clone, Copy)]
struct WastMiss {
    // Native cursor positions after the opener and before the rejected unit
    // (or at EOF). For ranged input both positions are clipped past gaps.
    first_entry: usize,
    last_entry: usize,
    // Rebind checks do need the rejected unit and any EOF read.
    read: ReadExtent,
    observed_end: usize, // UTF-16 lookahead in parser coordinates.
}

// Keep one failed span per delimiter. No spans survive a source rebind.
#[derive(Default)]
struct WastMissMemo {
    block: Option<WastMiss>,
    string: Option<WastMiss>,
}

impl WastMissMemo {
    fn matches(parser: &Parser) -> bool {
        let data = &parser.tables.token_data;
        let row = |at, accepts: &[[u16; 2]], edges: &[[u16; 3]]| {
            Row::read(data, at)
                .is_some_and(|row| row.mask == END && row.accepts == accepts && row.edges == edges)
        };
        // @codemirror/lang-wast 6.0.2, internal group zero. Verify the
        // accepting opener and closer, and every edge through the body.
        matches!(&parser.tokenizers[..], [Tokenizer::Internal(0)])
            && row(
                0,
                &[],
                &[
                    [9, 10, 45],
                    [10, 11, 45],
                    [13, 14, 45],
                    [32, 33, 45],
                    [34, 35, 50],
                    [36, 37, 124],
                    [40, 41, 282],
                    [41, 42, 343],
                    [43, 44, 348],
                    [45, 46, 348],
                    [48, 49, 357],
                    [49, 58, 446],
                    [59, 60, 612],
                    [97, 123, 641],
                ],
            )
            && row(WAST_BLOCK_OPEN, &[[5, END]], &[[59, 60, 290]])
            && row(
                WAST_BLOCK_BODY,
                &[],
                &[
                    [0, 59, 290],
                    [59, 60, 308],
                    [60, 55296, 290],
                    [55296, 56320, 337],
                    [57344, 0, 290],
                ],
            )
            && row(
                WAST_BLOCK_SEMICOLON,
                &[],
                &[
                    [0, 41, 290],
                    [41, 42, 332],
                    [42, 59, 290],
                    [59, 60, 308],
                    [60, 55296, 290],
                    [55296, 56320, 337],
                    [57344, 0, 290],
                ],
            )
            && row(332, &[[2, END]], &[])
            && row(WAST_BLOCK_LOW_SURROGATE, &[], &[[56320, 57344, 290]])
    }
}

// State 171 of @lezer/xml accepts text in both quoted-attribute groups.
// Remember only contiguous ASCII transitions that actually looped in this
// row. A hit starts with its group's accepted token and resumes in the same
// row before the first unproved unit. No term, delimiter or EOF is inferred.
const XML_ATTRIBUTE_TEXT: usize = 171;

pub(super) struct TokenCache<'a> {
    input: Input<'a>,
    wast_misses: Option<WastMissMemo>,
    xml_attribute_run: Option<std::ops::Range<usize>>,
    slots: Vec<Option<Cached>>,
    pub(super) reduction_gotos: Option<ReductionGotos>,
    pub(super) reads: Option<Cell<ReadExtent>>,
    single_actions: SingleActionMemo,
    track_lookahead: bool,
    precise_dfa_reads: bool,
    // Configured node identities for physical output made from this input.
    pub(super) physical_node_types: Option<Arc<crate::tree::cold::wast::PhysicalRows>>,
}

impl<'a> TokenCache<'a> {
    pub(super) fn new(
        source: impl Into<Cow<'a, str>>,
        parser: &Parser,
        track_lookahead: bool,
    ) -> Self {
        Self::with_source(Source::Bytes(source.into()), parser, track_lookahead)
    }

    pub(super) fn with_source(source: Source<'a>, parser: &Parser, track_lookahead: bool) -> Self {
        Self {
            input: Input::new(source),
            wast_misses: None,
            xml_attribute_run: (track_lookahead
                && parser.xml_recovery_profile
                && Row::read(&parser.tables.token_data, XML_ATTRIBUTE_TEXT)
                    .is_some_and(|row| row.accepts == [[7, 1], [44, 8], [46, 16]]))
            .then_some(0..0),
            slots: (0..parser.tokenizers.len()).map(|_| None).collect(),
            reduction_gotos: None,
            reads: None,
            single_actions: SingleActionMemo::Disabled,
            track_lookahead,
            precise_dfa_reads: false,
            physical_node_types: None,
        }
    }

    pub(super) fn memoize_wast_misses(&mut self, parser: &Parser) {
        debug_assert!(self.track_lookahead);
        if WastMissMemo::matches(parser) {
            self.wast_misses = Some(WastMissMemo::default());
        }
    }

    pub(super) fn track_lookahead(&mut self) {
        self.track_lookahead = true;
    }

    pub(super) fn use_precise_dfa_reads(&mut self) {
        debug_assert!(!self.track_lookahead);
        self.precise_dfa_reads = true;
    }

    pub(super) fn memoize_indexed_single_actions(&mut self) {
        if matches!(self.single_actions, SingleActionMemo::Disabled) {
            self.single_actions = SingleActionMemo::Indexed(Box::new([None; SINGLE_ACTION_SLOTS]));
        }
    }

    pub(super) fn input_source(&self) -> &Source<'a> {
        self.input.source()
    }

    pub(super) fn lexical_start(&self, start: usize) -> usize {
        self.input.source().lexical_start(start)
    }

    /// Copy cache entries after validating all input they observed.
    pub(super) fn copy_for_input<'b>(&self, source: Source<'b>) -> TokenCache<'b> {
        TokenCache {
            input: Input::new(source),
            wast_misses: self.wast_misses.as_ref().map(|_| WastMissMemo::default()),
            xml_attribute_run: self.xml_attribute_run.as_ref().map(|_| 0..0),
            slots: self.slots.clone(),
            reduction_gotos: self.reduction_gotos.clone(),
            reads: self.reads.clone(),
            single_actions: self.single_actions.clone(),
            track_lookahead: self.track_lookahead,
            precise_dfa_reads: self.precise_dfa_reads,
            physical_node_types: self.physical_node_types.clone(),
        }
    }

    pub(super) fn restore_entries(&mut self, saved: &TokenCache<'_>) {
        let mut restored = saved.copy_for_input(Source::Units(Cow::Borrowed(&[])));
        std::mem::swap(&mut self.input, &mut restored.input);
        *self = restored;
    }

    pub(super) fn needs_byte_projection(&self) -> bool {
        matches!(self.input_source(), Source::Bytes(s) if s.len() != self.input.len())
    }

    pub(super) fn byte_offset(&self, unit: usize) -> usize {
        self.input
            .byte_end(unit)
            .expect("byte tokenizer recorded a scalar boundary")
    }

    pub(super) fn utf16_offset(&self, byte: usize) -> usize {
        self.input.utf16_offset(byte)
    }

    // Call only after checking all observed input. Cached slots still refer
    // to the same bytes, but the UTF-16 index must include the new tail.
    pub(super) fn rebind_input(&mut self, source: Source<'a>) {
        if let Some(memo) = &mut self.wast_misses {
            *memo = WastMissMemo::default();
        }
        if let Some(run) = &mut self.xml_attribute_run {
            *run = 0..0;
        }
        self.input = Input::new(source);
        self.prepare_input();
    }

    pub(super) fn at_eof(&self, at: usize) -> bool {
        let eof = at == self.input.source().len();
        ReadExtent::observe(self.reads.as_ref(), at, eof);
        eof
    }

    pub(super) fn skip_bad_unit(&self, start: usize) -> (usize, bool) {
        let step = self.input.source().next_step(start);
        ReadExtent::observe(self.reads.as_ref(), step.0, false);
        step
    }

    pub(super) fn prepare_input(&self) {
        self.input.prepare();
    }

    // Return None for a target at or beyond EOF. Round up a target inside a
    // surrogate pair to the next scalar boundary.
    pub(super) fn cutoff_after(&self, start: usize, units: usize) -> Option<usize> {
        let target = self.input.utf16_offset(start).saturating_add(units);
        (target < self.input.len()).then(|| {
            self.input.byte_end(target).unwrap_or_else(|| {
                self.input
                    .byte_end(target + 1)
                    .expect("end of surrogate pair")
            })
        })
    }

    pub(super) fn cursor<'b>(&'b self, start: usize, work: &'b Work) -> TokenInput<'b> {
        self.input.cursor(start, work, self.reads.as_ref())
    }

    pub(super) fn actions(
        &mut self,
        stack: &StackView<'_>,
        state: State,
        limit: ActionLimit,
        found: &mut Vec<Candidate>,
    ) -> Result<ActionScan, ParseError> {
        let (parser, work) = (stack.parser, stack.work);
        let start = stack.byte_offset();
        let mask = state.tokenizer_mask;
        let context = if parser
            .context_tracker
            .as_ref()
            .is_some_and(|tracker| tracker.token_cache_ignores_context)
        {
            None
        } else {
            stack.context_value()
        };
        let mut main = None;
        let mut lookahead = 0;
        found.clear();
        let push = |action, term, end, found: &mut Vec<Candidate>| {
            if matches!(limit, ActionLimit::Split(_)) {
                work.spend(start, found.len())?;
            }
            // Keep the first token for duplicate packed actions.
            if found.iter().any(|&(prior, _)| prior == action) {
                return Ok(());
            }
            match limit {
                ActionLimit::Deterministic if !found.is_empty() => Err(ParseError::Ambiguous {
                    offset: start,
                    state: stack.state(),
                    term,
                }),
                ActionLimit::Split(limit) if found.len() == limit => {
                    Err(ParseError::LimitExceeded { offset: start })
                }
                _ => {
                    found.push((action, Token { term, end }));
                    Ok(())
                }
            }
        };
        let add = |term, end, found: &mut Vec<Candidate>, memo: &mut SingleActionMemo| {
            if let Some(index) = &parser.transitions {
                use crate::grammar::compact::Actions;
                work.spend(start, 1)?;
                match index.actions(stack.state(), term) {
                    Actions::Missing => return Ok(()),
                    Actions::Single(action) => return push(action, term, end, found),
                    Actions::Split(_) => (),
                }
            }
            let key = (state.actions_offset, state.skip_offset, term);
            let slot = memo.slot(key);
            if let Some(entry) = &slot {
                work.spend(start, 1)?;
                if let Some(saved) = entry
                    && key == saved.key
                {
                    work.spend(start, 1)?;
                    return push(saved.action, term, end, found);
                }
            }
            let mut single = slot.is_some();
            let mut matched = None;
            for (entry, action) in parser.tables.action_entries(state) {
                work.spend(start, 1)?;
                if entry == Some(term) {
                    if single {
                        single = matched.replace(action).is_none();
                    }
                } else if entry.is_none() {
                    // Other depends on earlier candidates, even if it does
                    // not add anything on this scan.
                    single = false;
                    if !found.is_empty() {
                        continue;
                    }
                } else {
                    continue;
                }
                push(action, term, end, found)?;
            }
            if single && let (Some(slot), Some(action)) = (slot, matched) {
                *slot = Some(SingleActionEntry { key, action });
            }
            Ok(())
        };
        for i in 0..self.slots.len() {
            if mask & (1 << i) == 0 {
                continue;
            }
            work.spend(start, 1)?;
            let tokenizer = &parser.tokenizers[i];
            let options = match tokenizer {
                Tokenizer::Internal(_) | Tokenizer::Local(_) => Default::default(),
                Tokenizer::External(tokenizer) => tokenizer.options,
            };
            if main.is_some() && !options.fallback {
                continue;
            }
            let scan = match &self.slots[i] {
                Some(cached)
                    if !options.contextual
                        && cached.start == start
                        && cached.mask == mask
                        && cached.context.as_ref() == context =>
                {
                    cached.scan
                }
                _ => {
                    let (token, lookahead) = self.read(parser, tokenizer, stack, work)?;
                    let scan = TokenScan {
                        token: token
                            .map(|token| {
                                if parser.specializers.is_empty() {
                                    Ok((token, None))
                                } else {
                                    parser.specialize(
                                        self.input_source(),
                                        start,
                                        token,
                                        stack,
                                        work,
                                    )
                                }
                            })
                            .transpose()?,
                        lookahead,
                    };
                    if !options.contextual {
                        self.slots[i] = Some(Cached {
                            start,
                            mask,
                            context: context.cloned(),
                            scan,
                        });
                    }
                    scan
                }
            };
            // Lezer observes every visited slot, including misses and cache hits.
            lookahead = lookahead.max(scan.lookahead);
            if let Some((token, extended)) = scan.token {
                // Only a non-extending tokenizer that adds a new action ends the scan.
                let previous = found.len();
                if let Some(term) = extended {
                    add(term, token.end, found, &mut self.single_actions)?;
                }
                add(token.term, token.end, found, &mut self.single_actions)?;
                if !options.extend {
                    main = Some(token);
                    if found.len() > previous {
                        break;
                    }
                }
            }
        }
        if main.is_none() && self.at_eof(start) {
            main = Some(Token {
                term: parser.eof,
                end: start,
            });
            add(parser.eof, start, found, &mut self.single_actions)?;
        }
        Ok(ActionScan { main, lookahead })
    }

    fn read(
        &mut self,
        parser: &Parser,
        tokenizer: &Tokenizer,
        stack: &StackView<'_>,
        work: &Work,
    ) -> Result<(Option<Token>, usize), ParseError> {
        let start = stack.byte_offset();
        let scan = Scan {
            input: &self.input,
            start,
            work,
            reads: self.reads.as_ref(),
            precise_dfa_reads: self.precise_dfa_reads,
        };
        let (token, observed) = match tokenizer {
            Tokenizer::Internal(group) => scan.dfa(
                start,
                &parser.tables.token_data,
                1 << group,
                &parser.precedence,
                self.wast_misses.as_mut(),
                self.xml_attribute_run
                    .as_mut()
                    .filter(|_| matches!(group, 3 | 4)),
            )?,
            Tokenizer::Local(group) => scan.local(group)?,
            Tokenizer::External(tokenizer) => self.read_external(parser, tokenizer, stack, work)?,
        };
        let mut lookahead = 0;
        if self.track_lookahead && observed > LOOKAHEAD_MARGIN {
            // Index once per parse, not once per token. An unsuccessful scan
            // uses Lezer's synthetic error end (one UTF-16 unit, clipped at EOF).
            let input = &self.input;
            let from = input.utf16_offset(start);
            let end = token.map_or_else(
                || match input.source() {
                    Source::Ranged(source) => source.clip(source.clip(start).saturating_add(1)),
                    _ => (from + 1).min(input.len()),
                },
                |token| input.utf16_offset(token.end),
            );
            if from + observed > end + LOOKAHEAD_MARGIN {
                lookahead = from + observed;
            }
        }
        Ok((token, lookahead))
    }

    fn read_external(
        &mut self,
        parser: &Parser,
        tokenizer: &super::ExternalTokenizer,
        stack: &StackView<'_>,
        work: &Work,
    ) -> Result<(Option<Token>, usize), ParseError> {
        let start = stack.byte_offset();
        let track_lookahead = self.track_lookahead;
        let lookahead = Cell::new(0);
        let mut cursor = self.cursor(start, work);
        let lexical_start = cursor.position();
        if track_lookahead {
            cursor.track_lookahead(&lookahead);
        }
        let token = (tokenizer.scan)(&mut cursor, stack)?;
        // The scan can start after a gap. `read` expects the extent relative
        // to the stack position, not the clipped cursor position.
        let from = if matches!(self.input.source(), Source::Ranged(_)) {
            start
        } else {
            lexical_start
        };
        let observed = lookahead.get().saturating_sub(from);
        // A callback can catch errors, but cannot reset the parser's budget.
        work.spend(start, 0)?;
        let Some(token) = token else {
            return Ok((None, observed));
        };
        parser.check_token_term(token.term, start)?;
        let end = (token.end >= lexical_start)
            .then(|| self.input.token_end(token.end))
            .flatten()
            .ok_or(ParseError::InvalidTokenEnd {
                offset: start,
                end: token.end,
            })?;
        // A callback can supply an end without reading those units. Even an
        // unselected token depends on those bytes for validity and specialization.
        ReadExtent::observe(self.reads.as_ref(), end, false);
        Ok((
            Some(Token {
                term: token.term,
                end,
            }),
            observed,
        ))
    }
}

impl Parser {
    fn check_token_term(&self, term: u16, offset: usize) -> Result<(), ParseError> {
        if !self.is_token_term(term) {
            return Err(ParseError::InvalidTokenTerm { offset, term });
        }
        Ok(())
    }

    fn specialize(
        &self,
        source: &Source<'_>,
        start: usize,
        token: Token,
        stack: &StackView<'_>,
        work: &Work,
    ) -> Result<(Token, Option<u16>), ParseError> {
        if let Some(index) = &self.transitions {
            work.spend(start, 1)?;
            if !index.specializes(token.term) {
                return Ok((token, None));
            }
        }
        for specializer in &self.specializers {
            work.spend(start, 1)?;
            if specializer.term != token.term {
                continue;
            }
            let lexeme = source.lexical_start(start)..token.end;
            // Specializers see the selected units, not the host bytes between
            // ranges. Charge that length before copying a disjoint lexeme.
            work.spend(
                start,
                match source {
                    Source::Ranged(input) => input.selected_len(&lexeme),
                    _ => lexeme.len(),
                },
            )?;
            let result = match source {
                Source::Bytes(source) => specializer.get(&source[lexeme], stack)?,
                Source::Units(source) => specializer.get_utf16(&source[lexeme]),
                Source::Ranged(source) => specializer.get_utf16(&source.lexeme(lexeme)),
            };
            work.spend(start, 0)?;
            match result {
                Some(Specialization::Replace(term)) => {
                    self.check_token_term(term, start)?;
                    return Ok((Token { term, ..token }, None));
                }
                Some(Specialization::Extend(term)) => {
                    self.check_token_term(term, start)?;
                    return Ok((token, Some(term)));
                }
                None => {}
            }
        }
        Ok((token, None))
    }
}

struct Scan<'a> {
    input: &'a Input<'a>,
    start: usize,
    work: &'a Work,
    reads: Option<&'a Cell<ReadExtent>>,
    precise_dfa_reads: bool,
}

enum ScanUnits<'a> {
    Bytes {
        chars: std::str::Chars<'a>,
        low: Option<u16>,
    },
    Exact(std::slice::Iter<'a, u16>),
    Ranged {
        input: &'a RangedUnits<'a>,
        index: usize,
    },
}

impl<'a> ScanUnits<'a> {
    fn new(source: &'a Source<'a>, at: usize) -> Self {
        match source {
            Source::Bytes(text) => Self::Bytes {
                chars: text[at..].chars(),
                low: None,
            },
            Source::Units(units) => Self::Exact(units[at..].iter()),
            Source::Ranged(input) => Self::Ranged {
                input,
                index: input.find(at),
            },
        }
    }

    fn next(&mut self, end: &mut usize) -> Option<u16> {
        match self {
            Self::Exact(units) => {
                let unit = *units.next()?;
                *end += 1;
                Some(unit)
            }
            Self::Ranged { input, index } => input.read(index, end),
            Self::Bytes { chars, low } => match low.take() {
                Some(unit) => Some(unit),
                None => {
                    let ch = chars.next()?;
                    let mut buffer = [0; 2];
                    let units = ch.encode_utf16(&mut buffer);
                    *low = units.get(1).copied();
                    *end += ch.len_utf8();
                    Some(units[0])
                }
            },
        }
    }

    fn at_boundary(&self) -> bool {
        !matches!(self, Self::Bytes { low: Some(_), .. })
    }
}

impl Scan<'_> {
    fn local(&self, group: &LocalTokenGroup) -> Result<(Option<Token>, usize), ParseError> {
        let scan = |at| self.dfa(at, &group.data, 1, &group.precedence, None, None);
        let first = scan(self.start)?;
        let Some(term) = group.else_token.filter(|_| first.0.is_none()) else {
            return Ok(first);
        };
        // Lezer resets token lookahead before accepting @else. Checkpoint
        // reads are cumulative and still include all the failed probes.
        // Probe each later scalar or unit boundary, not the end of the failed
        // match. A new token can overlap the characters read by a failed probe.
        // Do not probe EOF again as part of @else: it consumes only input.
        let source = self.input.source();
        let end = source.len();
        let start = source.lexical_start(self.start);
        let observed = start - self.start + 1;
        let mut at = start;
        let mut fallback_end = start;
        while at < end {
            self.work.spend(self.start, 1)?;
            if at != start && scan(at)?.0.is_some() {
                return Ok((
                    Some(Token {
                        term,
                        end: fallback_end,
                    }),
                    observed,
                ));
            }
            // Lezer accepts @else with a positive relative offset. At a seam
            // its end stays before the gap, but the next probe starts after it.
            fallback_end = source.next_step(at).0;
            at = source.lexical_start(fallback_end);
            ReadExtent::observe(self.reads, at, false);
        }
        ReadExtent::observe(self.reads, end, true);
        Ok(((end > start).then_some(Token { term, end }), observed))
    }

    fn dfa(
        &self,
        at: usize,
        data: &[u16],
        mask: u16,
        precedence: &[u16],
        mut wast_misses: Option<&mut WastMissMemo>,
        mut xml_run: Option<&mut std::ops::Range<usize>>,
    ) -> Result<(Option<Token>, usize), ParseError> {
        let source = self.input.source();
        let rank = |term| precedence.get(usize::from(term)).copied().unwrap_or(END);
        let mut state = 0;
        let mut token: Option<Token> = None;
        let mut end = source.lexical_start(at);
        let mut units = ScanUnits::new(source, end);
        let ranged = matches!(units, ScanUnits::Ranged { .. });
        let mut eof_steps = 0;
        let mut block_entry = None;
        let mut string_entry = None;
        // InputStream.reset observes the first unit. Each successful advance
        // can observe one more, even if the target row is outside this group.
        let mut observed = if ranged { end - self.start + 1 } else { 1 };
        loop {
            let row = Row::read(data, state).expect("validated DFA row");
            if row.mask & mask == 0 {
                break;
            }
            self.work.spend(self.start, 1)?;
            // A DFA sees UTF-16 code units. A byte range cannot end between
            // the high and low surrogates of a Rust `char`.
            if units.at_boundary() {
                for &[term, groups] in row.accepts {
                    self.work.spend(self.start, 1)?;
                    if groups & mask != 0
                        && token.is_none_or(|prev| {
                            let old_rank = rank(prev.term);
                            let new_rank = rank(term);
                            // Unlisted terms come first. A term can extend its match.
                            term == prev.term
                                || old_rank == END
                                || new_rank == END
                                || new_rank < old_rank
                        })
                    {
                        token = Some(Token { term, end });
                        break;
                    }
                }
            }
            if state == XML_ATTRIBUTE_TEXT
                && let Some(run) = &xml_run
                && run.contains(&end)
                && token
                    .is_some_and(|t| t.end == end && matches!((mask, t.term), (8, 44) | (16, 46)))
            {
                observed += run.end - end;
                end = run.end;
                units = ScanUnits::new(source, end);
                continue;
            }
            // Strict structural WAST proofs need only semantic reads. An
            // edge-less row cannot use the next unit (including EOF).
            if self.precise_dfa_reads && row.edges.is_empty() {
                break;
            }
            let before_read = end;
            let unit = units.next(&mut end);
            if unit.is_none() {
                // EOF edges do not advance the input. A finite DFA cannot
                // follow this many consecutive EOF edges without a cycle.
                eof_steps += 1;
                if eof_steps > data.len() / 3 {
                    return Err(ParseError::LimitExceeded { offset: self.start });
                }
            }
            let Some(next) = row.edge(unit) else {
                if observed > LOOKAHEAD_MARGIN
                    && let Some(memo) = &mut wast_misses
                {
                    let miss = |first_entry| WastMiss {
                        first_entry,
                        last_entry: before_read,
                        read: ReadExtent {
                            end,
                            eof: unit.is_none(),
                        },
                        observed_end: self.input.utf16_offset(at) + observed,
                    };
                    if let Some(entry) = block_entry
                        && matches!(
                            state,
                            WAST_BLOCK_BODY | WAST_BLOCK_SEMICOLON | WAST_BLOCK_LOW_SURROGATE
                        )
                    {
                        memo.block = Some(miss(entry));
                    }
                    if let Some(entry) = string_entry
                        && token.is_none()
                    {
                        memo.string = Some(miss(entry));
                    }
                }
                break;
            };
            if state == XML_ATTRIBUTE_TEXT
                && next == state
                && let Some(run) = xml_run.as_deref_mut()
                && unit.is_some_and(|unit| unit < 128)
                && end == before_read + 1
                && end < source.len()
            {
                if run.end != before_read {
                    run.start = before_read;
                }
                run.end = end;
            }
            if ranged {
                if end < source.len() {
                    observed = end - self.start + 1;
                }
            } else {
                observed += usize::from(end < source.len() || !units.at_boundary());
            }
            if let Some(memo) = &wast_misses {
                let prior = if state == WAST_BLOCK_OPEN && next == WAST_BLOCK_BODY {
                    // A later opener inside a failed comment leaves the old scan
                    // in the semicolon row. Only ')' could distinguish it from
                    // the body row; that unit would have closed the old comment.
                    block_entry = Some(end);
                    memo.block
                } else if unit == Some(u16::from(b'"')) {
                    if state == 0 && next == WAST_STRING_BODY {
                        string_entry = Some(end);
                        memo.string
                    } else {
                        // Each escaped quote must leave exactly the state a new
                        // opening quote would enter at the same input position.
                        if next != WAST_STRING_BODY {
                            string_entry = None;
                        }
                        None
                    }
                } else {
                    None
                };
                if let Some(miss) = prior
                    && (miss.first_entry..=miss.last_entry).contains(&end)
                {
                    self.work.spend(self.start, 1)?;
                    ReadExtent::observe(self.reads, miss.read.end, miss.read.eof);
                    return Ok((token, miss.observed_end - self.input.utf16_offset(at)));
                }
            }
            state = next;
        }
        // Include units that did not match an edge, even if the chosen
        // token ended much earlier. A high surrogate covers the full char.
        ReadExtent::observe(self.reads, end, eof_steps != 0);
        Ok((token, observed))
    }
}
