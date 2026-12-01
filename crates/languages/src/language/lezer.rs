//! Lezer parser runtime and its CodeMirror language services.
//!
//! The parser uses strict LR, bounded GLR, or bounded recovery with version 14
//! Lezer tables. See [`codemirror_syntax`] for runtime behavior and limits.

mod bracket_handle;
mod fold;
mod fragments;
pub(super) mod indent;
mod job;
mod parser;
mod publication;
mod selection;
pub(super) mod service_node;

pub(in crate::language) use bracket_handle::match_lr_marked;
pub use bracket_handle::{BRACKET_MATCHING_HANDLE, LrBracketHandle};
pub use codemirror_language::lezer::{
    CLOSED_BY, GROUP, ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, NodeProp, NodePropSource,
    NodeType, OPENED_BY, StyleSelectorError, StyleTags, SyntaxNode, SyntaxTree, style_tags,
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
pub(crate) use job::LrParseJob;
pub(super) use job::rebind_normalized_tail;
pub use job::{LrParseOutput, LrParseStep};
pub use parser::{Parser, TreeFragment};
pub(crate) use publication::LrPublication;
pub use publication::LrStateExt;
pub use selection::select_lr_parent_syntax;
pub use service_node::LrSyntaxNode;
