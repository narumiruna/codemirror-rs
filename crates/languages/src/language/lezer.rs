//! Lezer parser runtime and its CodeMirror language services.
//!
//! The parser uses strict LR, bounded GLR, or bounded recovery with version 14
//! Lezer tables. See [`codemirror_syntax`] for runtime behavior and limits.

pub use super::unit_language::{has_number_language, published_tree_extension_utf16};

mod bracket_handle;
pub(in crate::language) mod byte_fragments;
mod byte_ranges;
mod fold;
mod fragments;
pub(super) mod indent;
mod job;
#[cfg(test)]
pub(super) mod packed_job_tests;
mod parser;
pub mod partial;
mod publication;
mod selection;
pub(super) mod service_node;
mod unit_bidi;
mod unit_brackets;
mod unit_fold;
mod unit_highlights;
pub(super) mod unit_indent;
mod unit_node;
pub(super) use unit_node::{UnitNode, disjoint_contains, numeric_child_matches};
mod unit_quotes;
mod unit_selection;

pub(in crate::language) use bracket_handle::match_lr_marked;
pub use bracket_handle::{BRACKET_MATCHING_HANDLE, LrBracketHandle};
pub(crate) use byte_ranges::{UnitIndex, parse_byte_input, parse_byte_ranges};
pub use codemirror_language::lezer::{
    CLOSED_BY, GROUP, ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, NodeProp, NodePropSource,
    NodeType, OPENED_BY, StyleSelectorError, StyleTags, SyntaxNode, SyntaxTree, UnknownPackedType,
    style_tags,
};
pub(crate) use codemirror_language::lezer::{
    ConfiguredHighlights, NodeTypes, STYLE_RULES, StyleRules, StyledNode, select_tags,
};
pub(in crate::language) use codemirror_syntax::session;
pub use codemirror_syntax::{
    Action, ActionKind, ContextTracker, DecodeError, ExternalOptions, ExternalToken,
    ExternalTokenizer, GrammarError, GrammarSpec, LocalTokenGroup, ParseError, ReuseStats,
    SERIALIZED_VERSION, SerializedTables, Specialization, Specializer, StackView, State,
    TableError, Tables, TokenInput, Tokenizer,
};
pub(super) use fold::viewport_fold;
pub use fold::{FOLD, LrFoldCallback, LrFoldNode};
pub(in crate::language) use fold::{FoldRowComparison, more_than_fifty_units, stock_fold};
pub(crate) use fragments::NormalizedEdges;
pub use indent::{INDENT, LrIndentContext, LrIndentStrategy};
pub(crate) use job::{LrParseJob, LrUnitParseJob};
pub use job::{LrParseOutput, LrParseStep};
mod prefix_clock;
pub(crate) mod timed;
pub use parser::{Parser, TreeFragment};
pub(crate) use prefix_clock::{PrefixBudget, PrefixClock};
pub(crate) use publication::LrPublication;
pub use publication::LrStateExt;
pub use selection::select_lr_parent_syntax;
pub use service_node::LrSyntaxNode;
pub use unit_bidi::unit_bidi_isolate_marks;
pub(in crate::language) use unit_brackets::unit_bracket_provider;
pub use unit_brackets::{
    LrUnitBracketContext, LrUnitBracketContextHandle, LrUnitBracketHandle,
    UNIT_BRACKET_MATCHING_CONTEXT_HANDLE, UNIT_BRACKET_MATCHING_HANDLE,
};
pub use unit_fold::{LrUnitFold, UNIT_FOLD};
pub(in crate::language) use unit_fold::{
    fold_unit_node, fold_unit_tree, stock_unit_comment_fold, stock_unit_fold,
};
pub use unit_highlights::{UnitHighlightSnapshot, parse_unit_highlights, unit_highlight_snapshot};
pub use unit_indent::{LrUnitIndent, LrUnitIndentContext, UNIT_INDENT};
pub(in crate::language) use unit_quotes::unit_quote_provider;
pub use unit_selection::{
    cursor_lr_syntax_utf16, number_parent_syntax, number_syntax_motion,
    select_lr_parent_syntax_utf16, select_lr_syntax_utf16,
};
pub(in crate::language) use unit_selection::{
    select_unit_parent, select_unit_parent_by, select_unit_parent_in_tree,
};
