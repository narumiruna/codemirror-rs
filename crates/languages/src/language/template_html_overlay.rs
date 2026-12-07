use std::{fmt, ops::Range, sync::Arc};

use super::{
    BodyFragment,
    body_fragments::overlay_fragments,
    html::{ChildServices, HtmlLanguage, HtmlUnitMount, SparseHtml},
    javascript::{JavascriptLanguage, JavascriptTop},
    lezer::{LrParseStep, ParseError, SyntaxNode, SyntaxTree},
};
use crate::{
    Assoc,
    utf16::{ChangeDesc, Text},
};

type Parse = dyn Fn(&[u16], &[Range<usize>]) -> Result<SyntaxTree, ParseError> + Send + Sync;

type ParseFragments = dyn Fn(&[u16], &[Range<usize>], &[BodyFragment<'_>]) -> Result<Arc<SyntaxTree>, ParseError>
    + Send
    + Sync;

pub(super) type MountStep = Box<dyn FnMut(usize, usize) -> Result<LrParseStep, ParseError> + Send>;
pub(super) type MountJobFactory =
    Arc<dyn Fn(Vec<u16>, &[Range<usize>]) -> Result<MountStep, ParseError> + Send + Sync>;

#[derive(Clone)]
enum Callback {
    Javascript(JavascriptLanguage, JavascriptTop),
    Stylesheet(Arc<super::template_mixed::Grammar>),
    Cold(Arc<Parse>),
    Fragments(Arc<ParseFragments>),
}

/// A synchronous nested parser for exact UTF-16 input. The callback receives
/// the whole source and nonempty ordered selections in document coordinates.
/// Return a tree relative to the first selection, counting gaps in node spans.
/// Return errors in document coordinates. Do not install services or perform I/O.
/// For bounded mixed work, use [`Self::javascript`] or supply a ranged job
/// with [`Self::with_worker`]. A synchronous callback cannot stop at a cutoff.
#[derive(Clone)]
pub struct UnitMountParser {
    parse: Callback,
    pub(super) worker: Option<MountJobFactory>,
}

impl UnitMountParser {
    /// Use a configured JavaScript parser for both synchronous and bounded mounts.
    pub fn javascript(language: &JavascriptLanguage, top: JavascriptTop) -> Self {
        Self {
            parse: Callback::Javascript(language.clone(), top),
            worker: None,
        }
    }

    /// Use the configured JSON parser and its bounded disjoint-range job.
    pub fn json(language: &crate::language_data::JsonLanguage) -> Self {
        let cold = language.clone();
        let worker = language.clone();
        Self::new(move |units, ranges| cold.parse_utf16_ranges(units, ranges)).with_worker(
            move |source, ranges| {
                let mut job = worker.parse_job_utf16_ranges(source, ranges)?;
                Ok(move |at, rounds| job.advance(at, rounds))
            },
        )
    }

    /// Mount the configured CSS grammar, including its top rule and node properties.
    pub fn css(language: &super::css::CssLanguage) -> Self {
        Self::stylesheet(language.physical_grammar())
    }

    /// Mount the configured Less grammar in a synchronous or bounded host.
    pub fn less(language: &super::less::LessLanguage) -> Self {
        Self::stylesheet(language.physical_grammar())
    }

    /// Mount the configured Sass grammar, preserving its dialect and top rule.
    pub fn sass(language: &super::sass::SassLanguage) -> Self {
        Self::stylesheet(language.physical_grammar())
    }

    fn stylesheet(grammar: super::template_mixed::Grammar) -> Self {
        Self {
            parse: Callback::Stylesheet(Arc::new(grammar)),
            worker: None,
        }
    }

    pub(super) fn same_stylesheet(&self, other: &Self) -> bool {
        matches!((&self.parse, &other.parse), (Callback::Stylesheet(a), Callback::Stylesheet(b)) if Arc::ptr_eq(a,b))
    }

    pub(super) fn stylesheet_grammar(&self) -> Option<&super::template_mixed::Grammar> {
        match &self.parse {
            Callback::Stylesheet(grammar) => Some(grammar),
            _ => None,
        }
    }

    pub(super) fn is_bounded(&self) -> bool {
        self.worker.is_some()
            || matches!(
                self.parse,
                Callback::Javascript(_, _) | Callback::Stylesheet(_)
            )
    }

    pub(super) fn javascript_config(&self) -> Option<(&JavascriptLanguage, JavascriptTop)> {
        match &self.parse {
            Callback::Javascript(js, top) => Some((js, *top)),
            _ => None,
        }
    }

    pub fn new(
        parse: impl Fn(&[u16], &[Range<usize>]) -> Result<SyntaxTree, ParseError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            parse: Callback::Cold(Arc::new(parse)),
            worker: None,
        }
    }

    /// Supply candidates from the previous base tree on same-configuration
    /// Jinja, Liquid and PHP edits. Standalone HTML routes and cold parses
    /// pass no candidates. The parser must validate context before reuse.
    pub fn new_with_fragments(
        parse: impl Fn(
            &[u16],
            &[Range<usize>],
            &[BodyFragment<'_>],
        ) -> Result<Arc<SyntaxTree>, ParseError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            parse: Callback::Fragments(Arc::new(parse)),
            worker: None,
        }
    }

    /// Supply the bounded counterpart of this leaf parser. The factory owns
    /// the span of the mount (including gaps). Ranges, cutoffs, node spans,
    /// and errors count from its start. A mount beyond the cutoff receives
    /// empty input. The job must honor the requested cutoff and round limit;
    /// the synchronous parser still handles full editor attachments.
    pub fn with_worker<F>(
        mut self,
        start: impl Fn(Vec<u16>, &[Range<usize>]) -> Result<F, ParseError> + Send + Sync + 'static,
    ) -> Self
    where
        F: FnMut(usize, usize) -> Result<LrParseStep, ParseError> + Send + 'static,
    {
        self.worker = Some(Arc::new(move |source, ranges| {
            Ok(Box::new(start(source, ranges)?))
        }));
        self
    }

    pub(super) fn parse(
        &self,
        units: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<Arc<SyntaxTree>, ParseError> {
        self.parse_with_previous(units, ranges, None)
    }

    pub(super) fn parse_with_previous(
        &self,
        units: &[u16],
        ranges: &[Range<usize>],
        previous: Option<PreviousMount<'_>>,
    ) -> Result<Arc<SyntaxTree>, ParseError> {
        let tree = match &self.parse {
            Callback::Javascript(js, top) => {
                Arc::new(js.parse_top_utf16_ranges(*top, units, ranges)?)
            }
            Callback::Stylesheet(grammar) => {
                let fragments = previous.map_or_else(Vec::new, |(old, selected, changes)| {
                    overlay_fragments(old, selected, ranges, changes)
                });
                let mut job =
                    super::css::timed::mounted_job((**grammar).clone(), units, ranges, &fragments)?;
                Arc::new(
                    job.advance(usize::MAX, usize::MAX)
                        .map_err(|e| e.map_offset(|at| at + ranges[0].start))?
                        .output
                        .expect("complete stylesheet mount")
                        .tree,
                )
            }
            Callback::Cold(parse) => Arc::new(parse(units, ranges)?),
            Callback::Fragments(parse) => {
                let fragments = previous.map_or_else(Vec::new, |(old, included, changes)| {
                    overlay_fragments(old, included, ranges, changes)
                });
                parse(units, ranges, &fragments)?
            }
        };
        let start = ranges[0].start;
        let end = ranges.last().unwrap().end;
        if tree.root().range() != (0..end - start) {
            return Err(ParseError::InvalidInputRange { offset: start, end });
        }
        Ok(tree)
    }
}

type PreviousMount<'a> = (&'a Arc<SyntaxTree>, &'a [Range<usize>], &'a ChangeDesc);

impl fmt::Debug for UnitMountParser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UnitMountParser")
    }
}

#[derive(Clone, Debug)]
pub(super) enum TemplateBase {
    Html(HtmlLanguage),
    Parser(UnitMountParser),
}

/// A single parser mounted across the selected text of a template. The
/// outer template owns the gaps. All public ranges use UTF-16 units.
#[derive(Debug)]
pub struct TemplateBaseOverlay {
    pub(super) syntax: SparseHtml,
    pub(super) services: ChildServices,
}

fn selected_ranges(outer: &SyntaxTree, raw_text: bool, cutoff: usize) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut pending = vec![outer.root()];
    while let Some(node) = pending.pop() {
        if node.range().start >= cutoff {
            continue;
        }
        if node.name() == "Text" || raw_text && node.name() == "RawText" {
            let range = node.range();
            if !range.is_empty() {
                if let Some(last) = ranges.last_mut().filter(|last| last.end == range.start) {
                    last.end = range.end;
                } else {
                    ranges.push(range);
                }
            }
        } else {
            pending.extend(node.children().rev());
        }
    }

    ranges
}

impl TemplateBaseOverlay {
    /// Return the selections for a base parser at this outer job's cutoff.
    /// A token starting before the cutoff can extend past it. A token that
    /// starts at the cutoff is not entered by the partial mount scan.
    /// Returns `None` if the job is not a Jinja, Liquid or PHP parser.
    pub fn ranges_for_prefix(output: &super::lezer::LrParseOutput) -> Option<Vec<Range<usize>>> {
        use crate::language_data::NativeLanguage;
        let raw_text = match output.language() {
            NativeLanguage::Jinja | NativeLanguage::Liquid => true,
            NativeLanguage::Php => false,
            _ => return None,
        };
        Some(selected_ranges(
            &output.tree,
            raw_text,
            if output.complete {
                usize::MAX
            } else {
                output.parsed_to
            },
        ))
    }

    pub(super) fn parse(
        outer: &SyntaxTree,
        text: &Text,
        units: &[u16],
        base: &TemplateBase,
        raw_text: bool,
        previous: Option<(&Self, &ChangeDesc)>,
    ) -> Result<Option<Self>, ParseError> {
        let ranges = selected_ranges(outer, raw_text, usize::MAX);
        if ranges.is_empty() {
            return Ok(None);
        }
        match base {
            TemplateBase::Html(html) => {
                Ok(html.parse_sparse(text, units, ranges)?.map(|html| Self {
                    syntax: html,
                    services: ChildServices::None,
                }))
            }
            TemplateBase::Parser(parser) => {
                let tree = parser.parse_with_previous(
                    units,
                    &ranges,
                    previous.map(|(old, changes)| (&old.syntax.tree, old.ranges(), changes)),
                )?;
                let services = ChildServices::for_tree(&tree);
                Ok(Some(Self {
                    syntax: SparseHtml {
                        tree,
                        ranges,
                        mounts: Vec::new(),
                    },
                    services,
                }))
            }
        }
    }

    /// Nonempty, merged document ranges sent to the parser.
    pub fn included_ranges(&self) -> &[Range<usize>] {
        &self.syntax.ranges
    }

    /// Selected document ranges in source order.
    pub fn ranges(&self) -> &[Range<usize>] {
        self.included_ranges()
    }

    /// The base tree relative to the first included unit. Positions include gaps.
    pub fn tree(&self) -> &SyntaxTree {
        &self.syntax.tree
    }

    /// The root and descendants in document coordinates.
    pub fn root_in_source(&self) -> SyntaxNode<'_> {
        self.syntax.root()
    }

    /// The root and descendants in document coordinates.
    pub fn root(&self) -> SyntaxNode<'_> {
        self.root_in_source()
    }

    /// Nested HTML mounts, if this overlay uses an HTML base.
    pub fn mounts(&self) -> &[HtmlUnitMount] {
        &self.syntax.mounts
    }

    /// Intersect a document range with the selected ranges. A piece can start
    /// or end between surrogate units. Gaps contribute no pieces.
    pub fn source_ranges(&self, range: Range<usize>) -> impl Iterator<Item = Range<usize>> + '_ {
        let first = self
            .syntax
            .ranges
            .partition_point(|part| part.end <= range.start);
        self.syntax.ranges[first..]
            .iter()
            .take_while(move |part| part.start < range.end)
            .filter_map(move |part| {
                let from = range.start.max(part.start);
                let to = range.end.min(part.end);
                (from < to).then_some(from..to)
            })
    }

    pub(super) fn contains(&self, position: usize, side: Option<Assoc>) -> bool {
        self.syntax.contains(position, side)
    }
}

pub type TemplateHtmlOverlay = TemplateBaseOverlay;
