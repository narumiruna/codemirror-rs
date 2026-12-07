//! Compose the existing LR jobs at one document cutoff. Do not shorten a token or
//! fill an excluded gap to produce a prefix.

use std::{fmt, ops::Range};

use super::{
    TemplateBaseOverlay, UnitMountParser, angular,
    html::HtmlLanguage,
    javascript::{JavascriptLanguage, JavascriptTop, javascript_language},
    lezer::{
        LrParseOutput, LrUnitParseJob, NodeTypes, ParseError, SyntaxTree,
        session::RecoveringSession,
    },
    template_html_overlay::{MountJobFactory, MountStep, TemplateBase},
    vue,
};
use crate::{ConfigurationError, language_data::NativeLanguage};

pub(super) mod attachment;
mod bytes;
mod viewport;
pub use viewport::{
    TemplateIdleClock, TemplateViewDelivery, TemplateViewTicket, TemplateViewWorker,
    template_view_worker_utf16,
};
mod reuse;
mod state;
pub use attachment::template_viewport_extension_utf16;
pub use state::TemplateMixedUnitWorker;

pub(super) type Grammar = (
    &'static codemirror_syntax::Parser,
    NodeTypes,
    NativeLanguage,
    bool,
);

#[derive(Clone)]
pub(super) enum LayerParser {
    Outer(Grammar, Option<TemplateBase>),
    Html(HtmlLanguage, NativeLanguage),
    Angular(angular::AngularRegionKind),
    Vue(vue::VueTop),
    Javascript(JavascriptLanguage, JavascriptTop),
    Stylesheet(UnitMountParser),
    Custom(MountJobFactory),
    Synchronous,
}

impl LayerParser {
    pub(super) fn custom(parser: &UnitMountParser) -> Self {
        if let Some(start) = &parser.worker {
            return Self::Custom(start.clone());
        }
        if parser.stylesheet_grammar().is_some() {
            return Self::Stylesheet(parser.clone());
        }
        parser
            .javascript_config()
            .map_or(Self::Synchronous, |(js, top)| {
                Self::Javascript(js.clone(), top)
            })
    }

    fn bounded(&self) -> bool {
        match self {
            Self::Outer(_, Some(TemplateBase::Html(base))) | Self::Html(base, _) => {
                base.bounded_routes()
            }
            Self::Outer(_, Some(TemplateBase::Parser(parser))) => parser.is_bounded(),
            Self::Synchronous => false,
            _ => true,
        }
    }

    fn start(
        &self,
        units: &[u16],
        child: &Child,
        cutoff: usize,
        root: bool,
        service_layout: bool,
        reuse: Option<&reuse::Candidates>,
    ) -> Result<MountStep, TemplateMixedError> {
        let origin = child.ranges[0].start;
        // An overlay can begin after the cutoff while its anchor starts before it.
        let end = if origin > cutoff {
            origin
        } else {
            child.ranges.last().unwrap().end
        };
        let source = units[origin..end].to_vec();
        let (parser, rows, kind, strict) = match self {
            Self::Outer(grammar, _) => grammar.clone(),
            Self::Stylesheet(style) => style.stylesheet_grammar().unwrap().clone(),
            Self::Html(html, _) => html.mixed_grammar(),
            Self::Angular(kind) => angular::region_grammar(*kind),
            Self::Vue(top) => vue::region_grammar(*top),
            Self::Custom(start) => {
                let ranges = if origin > cutoff {
                    Vec::new()
                } else {
                    relative_ranges(&child.ranges)
                };
                return start(source, &ranges).map_err(|e| absolute(e, origin));
            }
            Self::Synchronous => return Err(TemplateMixedError::SynchronousMount { at: origin }),
            Self::Javascript(js, top) => {
                // The direct stock route parses a contiguous body as a slice,
                // not as a JavaScript document the size of its HTML host.
                let len = if service_layout && child.ranges.len() == 1 {
                    source.len()
                } else {
                    units.len()
                };
                js.mixed_grammar(*top, len)
                    .map_err(|e| absolute(e, origin))?
            }
        };
        let mut session = if root || origin > cutoff {
            RecoveringSession::new_lr_units(parser, source, strict)
        } else {
            let ranges = relative_ranges(&child.ranges);
            RecoveringSession::new_lr_unit_ranges(parser, source, &ranges, strict)
                .map_err(|e| absolute(e, origin))?
        };
        if let Self::Stylesheet(style) = self {
            session.track_fragment_objects();
            if let Some(reuse) = reuse
                && origin <= cutoff
            {
                let fragments = reuse.stylesheet_fragments(style, &child.ranges);
                session.use_mounted_fragments(super::body_fragments::physical_gaps(
                    &fragments, origin,
                ));
            }
        }
        if service_layout
            && matches!(
                self,
                Self::Html(_, NativeLanguage::Angular | NativeLanguage::Vue)
                    | Self::Angular(_)
                    | Self::Vue(_)
            )
        {
            session.retain_template_layout();
        }
        let mut job = LrUnitParseJob::with_session(session, end - origin, rows, kind);
        Ok(Box::new(move |at, rounds| job.advance(at, rounds)))
    }

    fn children(
        &self,
        out: &LrParseOutput,
        input: &[u16],
        ranges: &[Range<usize>],
        cutoff: usize,
    ) -> Vec<Child> {
        if let Self::Outer(_, base) = self {
            let Some(base) = base else { return vec![] };
            let selected = TemplateBaseOverlay::ranges_for_prefix(out).unwrap();
            if selected.is_empty() {
                return vec![];
            }
            let parser = match base {
                TemplateBase::Html(html) => Self::Html(html.clone(), NativeLanguage::Html),
                TemplateBase::Parser(p) => Self::custom(p),
            };
            let mut child = Child::new(parser, out.tree.root().range(), selected.clone());
            child.overlay = Some(selected);
            return vec![child];
        }
        let root = out.tree.root_at(ranges[0].start).unwrap();
        let mut children = Vec::new();
        if let Self::Html(html, host) = self {
            children = html.mixed_children(
                root,
                input,
                ranges,
                cutoff,
                match host {
                    NativeLanguage::Angular => angular::is_angular_attribute,
                    NativeLanguage::Vue => vue::is_directive,
                    _ => |_| false,
                },
            );
            if *host == NativeLanguage::Html {
                return children;
            }
            // Angular and Vue scan the HTML tree ignoring mounts, even under
            // a configured element overlay. These are physical child trees;
            // an enclosing overlay can still mask them for editor queries.
        } else if !matches!(self, Self::Angular(_) | Self::Vue(_)) {
            return children;
        }
        let mut pending = vec![(root, None)];
        while let Some((node, parent)) = pending.pop() {
            let r = node.range();
            if r.start >= cutoff {
                continue;
            }
            let parser = match self {
                Self::Html(_, NativeLanguage::Angular) => {
                    angular::region_kind(node, &input[r.clone()]).map(Self::Angular)
                }
                Self::Html(_, NativeLanguage::Vue) => {
                    vue::region_top(node, &input[r.clone()]).map(Self::Vue)
                }
                Self::Angular(_) => angular::script_top(node, parent).map(stock_js),
                Self::Vue(_) => {
                    vue::expression_kind(node).map(|_| stock_js(JavascriptTop::SingleExpression))
                }
                _ => unreachable!(),
            };
            if let Some(parser) = parser {
                children.push(Child::replacement(parser, r));
            } else {
                pending.extend(node.children().rev().map(|child| (child, Some(node))));
            }
        }
        children
    }
}

fn stock_js(top: JavascriptTop) -> LayerParser {
    LayerParser::Javascript(javascript_language(Default::default()).clone(), top)
}

fn relative_ranges(ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let start = ranges[0].start;
    ranges
        .iter()
        .map(|r| r.start - start..r.end - start)
        .collect()
}

/// Failure of one mounted parser. An incomplete mixed result is not published.
#[derive(Debug)]
pub enum TemplateMixedError {
    State(ConfigurationError),
    Parse(ParseError),
    /// An opaque synchronous callback cannot stage a tree at a viewport cutoff.
    SynchronousMount {
        at: usize,
    },
}

impl fmt::Display for TemplateMixedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(e) => write!(f, "{e}"),
            Self::State(e) => write!(f, "invalid template state: {e:?}"),
            Self::SynchronousMount { at } => write!(f, "no bounded mount parser at {at}"),
        }
    }
}
impl std::error::Error for TemplateMixedError {}

fn absolute(error: ParseError, origin: usize) -> TemplateMixedError {
    TemplateMixedError::Parse(error.map_offset(|at| origin + at))
}

pub(super) struct Child {
    parser: LayerParser,
    anchor: Range<usize>,
    ranges: Vec<Range<usize>>,
    pub(super) overlay: Option<Vec<Range<usize>>>,
    pub(super) hidden: bool,
    pub(super) html_kind: Option<super::html::TemplateMountKind>,
    pub(super) element: Option<Range<usize>>,
}
impl Child {
    fn replacement(parser: LayerParser, range: Range<usize>) -> Self {
        Self::new(parser, range.clone(), vec![range])
    }

    pub(super) fn new(
        parser: LayerParser,
        anchor: Range<usize>,
        ranges: Vec<Range<usize>>,
    ) -> Self {
        Self {
            parser,
            anchor,
            ranges,
            overlay: None,
            hidden: false,
            html_kind: None,
            element: None,
        }
    }
}

/// A configured mixed parser for Jinja, Liquid, PHP, Angular, or Vue.
/// Cloning it does not copy any live work. HTML uses its configured dialect
/// and stock routes. For programmable leaf routes, use [`UnitMountParser::with_worker`]
/// or [`UnitMountParser::javascript`].
#[derive(Clone)]
pub struct TemplateMixedParser(LayerParser);
impl TemplateMixedParser {
    pub(super) fn outer(grammar: Grammar, base: Option<TemplateBase>) -> Self {
        Self(LayerParser::Outer(grammar, base))
    }

    /// Start a job at a fixed UTF-16 cutoff. For an accepted lossless state, pass
    /// `state.text().to_units()`. Start a new job after edits or reconfiguration.
    pub fn start_utf16(&self, source: Vec<u16>, upto: usize) -> TemplateMixedUnitJob {
        let len = source.len();
        TemplateMixedUnitJob {
            source,
            cutoff: upto.min(len),
            pending: vec![(None, Child::replacement(self.0.clone(), 0..len))],
            live: None,
            layers: Vec::new(),
            last_rounds: 0,
            service_layout: false,
            reuse: None,
        }
    }
}

/// One tree in a mixed result. `parent` indexes the same result. `anchor` and
/// `overlay` use document coordinates. The tree is relative to its first included
/// range; mounts are displayed at the first overlay position or anchor start.
#[derive(Debug)]
pub struct TemplateLayer {
    /// Index of the enclosing tree, or `None` for the outer tree.
    pub parent: Option<usize>,
    /// Range of the node on which the parser mounted.
    pub anchor: Range<usize>,
    /// Overlay before intersection with enclosing ranges. `None` for root
    /// and replacement trees.
    pub overlay: Option<Vec<Range<usize>>>,
    /// Input ranges after intersection. These are not a coverage claim.
    pub included: Vec<Range<usize>>,
    /// Typed tree. It can extend past the cutoff when a token crosses it.
    pub tree: SyntaxTree,
}

struct MountedLayer {
    layer: TemplateLayer,
    stylesheet: Option<UnitMountParser>,
    reused: Vec<reuse::Reused>,
    html_kind: Option<super::html::TemplateMountKind>,
}

/// Caller-driven, exact-unit parse work for one revision and one viewport.
/// The job visits outer, base, and nested grammars. It returns all trees together.
/// Scanning for mounts and staging trees are separate from live LR round limits.
/// No fragments or mounted trees from a previous revision are reused.
pub struct TemplateMixedUnitJob {
    source: Vec<u16>,
    cutoff: usize,
    pending: Vec<(Option<usize>, Child)>,
    live: Option<MountStep>,
    layers: Vec<MountedLayer>,
    last_rounds: usize,
    service_layout: bool,
    reuse: Option<std::sync::Arc<reuse::Candidates>>,
}

impl TemplateMixedUnitJob {
    /// Advance at most one grammar by `rounds` position rounds. `None` means no
    /// result. A completed or failed job returns no further results.
    pub fn advance(
        &mut self,
        rounds: usize,
    ) -> Result<Option<Vec<TemplateLayer>>, TemplateMixedError> {
        Ok(self
            .step(rounds)?
            .map(|layers| layers.into_iter().map(|m| m.layer).collect()))
    }

    fn step(&mut self, rounds: usize) -> Result<Option<Vec<MountedLayer>>, TemplateMixedError> {
        self.last_rounds = 0;
        if rounds == 0 {
            return Ok(None);
        }
        let result = self.advance_layer(rounds);
        if result.is_err() {
            self.pending.clear();
            self.layers.clear();
            self.live = None;
        }
        if self.pending.is_empty() {
            self.source = Vec::new();
        }
        result
    }

    // Spend a single live-round allowance across host and mounted parsers.
    fn advance_budget(
        &mut self,
        rounds: usize,
    ) -> Result<(usize, Option<Vec<MountedLayer>>), TemplateMixedError> {
        self.service_layout = true;
        let mut used = 0;
        while used < rounds && !self.pending.is_empty() {
            let was = self.layers.len();
            let layers = self.step(rounds - used)?;
            used += self.last_rounds;
            if layers.is_some() || (self.last_rounds == 0 && self.layers.len() == was) {
                return Ok((used, layers));
            }
        }
        Ok((used, None))
    }

    fn advance_layer(
        &mut self,
        rounds: usize,
    ) -> Result<Option<Vec<MountedLayer>>, TemplateMixedError> {
        let Some((parent, child)) = self.pending.last() else {
            return Ok(None);
        };
        let origin = child.ranges[0].start;
        if self.live.is_none() {
            self.live = Some(child.parser.start(
                &self.source,
                child,
                self.cutoff,
                parent.is_none(),
                self.service_layout,
                self.reuse.as_deref(),
            )?);
        }
        let end = child.ranges.last().unwrap().end;
        let target = self.cutoff.min(end).saturating_sub(origin);
        let step = self.live.as_mut().unwrap()(target, rounds).map_err(|e| absolute(e, origin))?;
        self.last_rounds = step.rounds;
        let Some(out) = step.output else {
            return Ok(None);
        };
        if !out.covers(target, end - origin) {
            return Ok(None);
        }
        if out.tree.root().range().start != 0 || out.tree.root().range().end > end - origin {
            return Err(TemplateMixedError::Parse(ParseError::InvalidInputRange {
                offset: origin,
                end,
            }));
        }
        self.live = None;
        let (parent, child) = self.pending.pop().unwrap();
        if !child.hidden {
            let index = self.layers.len();
            let cutoff = if self.cutoff == self.source.len() {
                usize::MAX
            } else {
                self.cutoff
            };
            let mut children = child
                .parser
                .children(&out, &self.source, &child.ranges, cutoff);
            let mut reused = Vec::new();
            if let Some(candidates) = &self.reuse
                && let LayerParser::Html(_, host) = child.parser
            {
                children.retain(|c| {
                    match candidates.select(
                        c,
                        self.cutoff,
                        host == NativeLanguage::Html,
                        &child.ranges,
                    ) {
                        Some(body) => {
                            reused.push(body);
                            false
                        }
                        None => true,
                    }
                });
            }
            self.pending
                .extend(children.into_iter().rev().map(|c| (Some(index), c)));
            self.layers.push(MountedLayer {
                reused,
                html_kind: child.html_kind,
                stylesheet: match child.parser {
                    LayerParser::Stylesheet(parser) => Some(parser),
                    _ => None,
                },
                layer: TemplateLayer {
                    parent,
                    anchor: if parent.is_none() {
                        out.tree.root().range()
                    } else {
                        child.anchor
                    },
                    overlay: child.overlay,
                    included: child.ranges,
                    tree: out.tree,
                },
            });
        }
        Ok(self
            .pending
            .is_empty()
            .then(|| std::mem::take(&mut self.layers)))
    }
}
