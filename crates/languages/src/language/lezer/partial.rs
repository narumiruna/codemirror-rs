//! Composable exact-unit parse wrappers. Later configurations wrap earlier ones.
use super::{ParseError, SyntaxTree};
use std::{any::Any, fmt, ops::Range, sync::Arc};

/// An unchanged interval offered to the parser, in document coordinates.
#[derive(Clone)]
pub struct ParseFragment {
    pub tree: Arc<SyntaxTree>,
    pub old: Range<usize>,
    pub new: Range<usize>,
    pub offset: isize,
    pub open_start: bool,
    pub open_end: bool,
}

#[derive(Clone)]
pub struct ParseInput {
    pub units: Arc<[u16]>,
    pub ranges: Arc<[Range<usize>]>,
    pub fragments: Arc<[ParseFragment]>,
}

/// A wrapper may forward this object or return a new tree. Replacing the
/// tree drops the old parser's fragment receipts.
pub struct PartialTree {
    tree: SyntaxTree,
    complete: bool,
    evidence: Option<Box<dyn Any + Send + Sync>>,
}
impl PartialTree {
    pub fn new(tree: SyntaxTree) -> Self {
        Self {
            tree,
            complete: true,
            evidence: None,
        }
    }
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
    pub fn is_complete(&self) -> bool {
        self.complete
    }
    pub fn into_tree(self) -> SyntaxTree {
        self.tree
    }
    pub(crate) fn record<T: Any + Send + Sync>(
        tree: SyntaxTree,
        complete: bool,
        evidence: T,
    ) -> Self {
        Self {
            tree,
            complete,
            evidence: Some(Box::new(evidence)),
        }
    }
    pub(crate) fn take<T: Any + Default>(self) -> (SyntaxTree, bool, T) {
        (
            self.tree,
            self.complete,
            self.evidence
                .and_then(|e| e.downcast::<T>().ok())
                .map(|e| *e)
                .unwrap_or_default(),
        )
    }
}

pub trait PartialParse: Send {
    /// Run at most `rounds` parser rounds. `upto` is the native host's soft
    /// viewport boundary. A staged tree does not close this parser.
    fn advance(&mut self, upto: usize, rounds: usize) -> Result<Option<PartialTree>, ParseError>;
    fn parsed_pos(&self) -> usize;
    /// Set a hard stop. A subsequent stop must not increase its position.
    fn stop_at(&mut self, pos: usize);
    fn stopped_at(&self) -> Option<usize>;
}
pub type Partial<'a> = Box<dyn PartialParse + 'a>;

type Wrap = dyn for<'a> Fn(Partial<'a>, ParseInput) -> Partial<'a> + Send + Sync;
#[derive(Clone)]
pub struct ParseWrapper(Arc<Wrap>);
impl ParseWrapper {
    pub fn new(
        f: impl for<'a> Fn(Partial<'a>, ParseInput) -> Partial<'a> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(f))
    }
}
impl fmt::Debug for ParseWrapper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ParseWrapper")
    }
}
pub(crate) fn compose<'a>(
    inner: Partial<'a>,
    input: ParseInput,
    wrappers: &[ParseWrapper],
) -> Partial<'a> {
    wrappers
        .iter()
        .fold(inner, |parse, wrap| (wrap.0)(parse, input.clone()))
}
pub(crate) fn finish(parse: &mut dyn PartialParse, len: usize) -> Result<PartialTree, ParseError> {
    for _ in 0..len.saturating_add(32) {
        if let Some(result) = parse.advance(usize::MAX, usize::MAX)? {
            return Ok(result);
        }
    }
    Err(ParseError::LimitExceeded {
        offset: parse.parsed_pos(),
    })
}
