//! YAML front matter parsing and attachment with exact UTF-16 positions.

use std::{
    ops::Range,
    sync::{Arc, LazyLock, OnceLock},
};

mod fragments;
mod partial;
pub(in crate::language::yaml) mod worker;
pub use fragments::BodyFragment;
use fragments::body_fragments;
pub use partial::{FrontmatterChildJob, FrontmatterUnitJob};
pub use worker::FrontmatterWorkerLanguage;

use crate::{
    Assoc, ConfigurationError, LanguageData,
    language::{
        css::utf16::Options as CssOptions,
        javascript::{JavascriptOptions, cold_jsx_at, jsx_data_utf16},
        lezer::{
            LanguageFacet, ParseError, SyntaxNode, SyntaxTree, UnitNode, numeric_child_matches,
            unit_bracket_provider, unit_quote_provider,
        },
        unit_language,
        utf16::{FoldSyntax, IndentSyntax, fold_syntax_provider, indent_syntax_provider},
        wast::wast_sublanguage_data_utf16,
    },
    language_data::{NativeLanguage, YamlLanguage, yaml_language},
    utf16::{ChangeDesc, EditorState, Extension, Facet, StateContext, StateField, Text},
};

/// A nested tree and its range in the outer document. Its own node ranges
/// start at zero, including for an empty mount.
#[derive(Debug)]
pub struct FrontmatterMount {
    pub range: Range<usize>,
    pub tree: Arc<SyntaxTree>,
}

impl FrontmatterMount {
    /// Read the effective data facet of this mounted parser's root.
    pub fn data_facet(&self) -> Option<&LanguageFacet> {
        self.tree.root().node_type()?.data_facet()
    }
}

/// The outer syntax and direct mounts of `yamlFrontmatter`. The trees are
/// separate; this type does not install a parser in an editor state.
#[derive(Debug)]
pub struct YamlUnitFrontmatter {
    pub wrapper: SyntaxTree,
    /// First header and body. Recovery can add more direct mounts.
    pub header: Option<FrontmatterMount>,
    pub body: Option<FrontmatterMount>,
    extra: Vec<(bool, FrontmatterMount)>,
}

impl YamlUnitFrontmatter {
    /// Parse stored breaks as one LF and preserve content units. Only the
    /// outer grammar's `FrontmatterContent` and `Body` are parsed as mounts.
    /// Pass a configured body parser that returns a tree with local ranges
    /// for the supplied input. Recovery can produce multiple body nodes.
    /// The parser runs once per body, including an empty body.
    /// Nested parse errors use positions in the outer document.
    pub fn parse(
        text: &Text,
        mut content: impl FnMut(&[u16]) -> Result<SyntaxTree, ParseError>,
    ) -> Result<Self, ParseError> {
        let source = text.to_units();
        Self::parse_ranges(&source, std::slice::from_ref(&(0..source.len())), |s, r| {
            contiguous_body(s, r, &mut content)
        })
    }

    /// Parse selected UTF-16 ranges without removing gaps. Wrapper and mount
    /// positions start at the first selected range. The body parser receives
    /// the full source and the absolute ranges inside its mount. For an empty
    /// body the pin calls the parser on empty input at zero instead.
    pub fn parse_ranges(
        source: &[u16],
        ranges: &[Range<usize>],
        mut content: impl FnMut(&[u16], &[Range<usize>]) -> Result<SyntaxTree, ParseError>,
    ) -> Result<Self, ParseError> {
        Self::parse_with_header(
            source,
            ranges,
            |s, r| yaml_language().parse_utf16_ranges(s, r).map(Arc::new),
            |s, r| content(s, r).map(Arc::new),
        )
    }

    fn parse_with_header(
        source: &[u16],
        ranges: &[Range<usize>],
        mut header: impl FnMut(&[u16], &[Range<usize>]) -> Result<Arc<SyntaxTree>, ParseError>,
        mut content: impl FnMut(&[u16], &[Range<usize>]) -> Result<Arc<SyntaxTree>, ParseError>,
    ) -> Result<Self, ParseError> {
        let wrapper = super::tree::parse_utf16_ranges(source, ranges)?;
        let holders = holders(&wrapper, None);
        let mut syntax = Self::outer(wrapper);
        for (is_header, range) in holders {
            let mount = if is_header {
                parse_mount(source, ranges, range, &mut header)?
            } else {
                parse_mount(source, ranges, range, &mut content)?
            };
            syntax.push_mount(is_header, mount);
        }
        Ok(syntax)
    }

    fn outer(wrapper: SyntaxTree) -> Self {
        Self {
            wrapper,
            header: None,
            body: None,
            extra: Vec::new(),
        }
    }

    fn push_mount(&mut self, header: bool, mount: FrontmatterMount) {
        let slot = if header {
            &mut self.header
        } else {
            &mut self.body
        };
        if slot.is_none() {
            *slot = Some(mount);
        } else {
            self.extra.push((header, mount));
        }
    }

    /// Visit the direct parser mounts, including recovered Body holders.
    pub fn direct_mounts(&self) -> impl Iterator<Item = (&'static str, &FrontmatterMount)> {
        self.header
            .iter()
            .map(|m| ("FrontmatterContent", m))
            .chain(self.body.iter().map(|m| ("Body", m)))
            .chain(
                self.extra
                    .iter()
                    .map(|(h, m)| (if *h { "FrontmatterContent" } else { "Body" }, m)),
            )
    }

    pub(in crate::language) fn mount_on(&self, node: SyntaxNode<'_>) -> Option<&FrontmatterMount> {
        if !matches!(node.name(), "Body" | "FrontmatterContent") {
            return None;
        }
        self.direct_mounts()
            .find_map(|(name, m)| (name == node.name() && m.range == node.range()).then_some(m))
    }

    pub(crate) fn mounts(&self) -> impl Iterator<Item = &FrontmatterMount> {
        self.direct_mounts().map(|(_, m)| m)
    }

    /// Resolve a direct mount at a UTF-16 position. At a nonempty mount's
    /// edge, `Before` enters at its end and `After` enters at its start.
    /// Empty mounts and positions in wrapper syntax do not contain a cursor.
    pub fn mount_at(&self, position: usize, side: Assoc) -> Option<&FrontmatterMount> {
        self.mounts().find(|mount| {
            let range = &mount.range;
            match side {
                Assoc::Before => range.start < position && position <= range.end,
                Assoc::After => range.start <= position && position < range.end,
            }
        })
    }

    fn mount_at_numeric_side(&self, position: usize, side: f64) -> Option<&FrontmatterMount> {
        // The pin's top lookup ignores packed wrapper tokens (such as DashLine).
        // Select the outer holder first, even when it has no matching mount.
        let holder = self.wrapper.root().children().find(|node| {
            matches!(node.name(), "Frontmatter" | "Body")
                && numeric_child_matches(node.range(), position, side)
        })?;
        let mount = if holder.name() == "Frontmatter" {
            holder.children().find_map(|n| self.mount_on(n))?
        } else {
            self.mount_on(holder)?
        };
        numeric_child_matches(mount.range.clone(), position, side).then_some(mount)
    }

    // Completion uses a left-biased lookup and never enters the header.
    // The projected tree must cover exactly the body mount.
    pub(in crate::language) fn body_root_before(
        &self,
        position: usize,
        accepts: impl FnOnce(&FrontmatterMount) -> bool,
    ) -> Option<SyntaxNode<'_>> {
        let body = self.mount_at(position, Assoc::Before)?;
        if !self
            .direct_mounts()
            .any(|(name, m)| name == "Body" && std::ptr::eq(m, body))
            || !accepts(body)
        {
            return None;
        }
        body.tree
            .root_at(body.range.start)
            .filter(|root| root.range() == body.range)
    }
}

fn holders(tree: &SyntaxTree, cutoff: Option<usize>) -> Vec<(bool, Range<usize>)> {
    let mut nodes = vec![tree.root()];
    let mut out = vec![];
    while let Some(node) = nodes.pop() {
        if cutoff.is_some_and(|at| node.range().start >= at) {
            continue;
        }
        match node.name() {
            "Body" | "FrontmatterContent" => {
                out.push((node.name() == "FrontmatterContent", node.range()))
            }
            _ => nodes.extend(node.children().rev()),
        }
    }
    out
}

type PreviousBody<'a> = Option<(&'a YamlUnitFrontmatter, &'a ChangeDesc)>;
type BodyParser = dyn Fn(&[u16], &[Range<usize>], PreviousBody<'_>) -> Result<Arc<SyntaxTree>, ParseError>
    + Send
    + Sync;

struct Parsers {
    header: YamlLanguage,
    content: Box<BodyParser>,
}

/// An installable YAML front matter wrapper. The content parser supplies the
/// body tree and its configured root facet. Clones share parser identity.
#[derive(Clone)]
pub struct YamlUnitFrontmatterLanguage(Arc<Parsers>);

impl YamlUnitFrontmatterLanguage {
    /// Use the stock YAML header parser.
    pub fn new(
        content: impl Fn(&[u16]) -> Result<SyntaxTree, ParseError> + Send + Sync + 'static,
    ) -> Self {
        Self::with_header(yaml_language().clone(), content)
    }

    /// Parse the configured Css body with mapped physical fragments.
    pub fn with_css(language: crate::language::css::CssLanguage) -> Self {
        Self::with_stylesheet(language.physical_grammar())
    }

    /// Parse the configured Less body with mapped physical fragments.
    pub fn with_less(language: crate::language::less::LessLanguage) -> Self {
        Self::with_stylesheet(language.physical_grammar())
    }

    /// Parse the configured Sass body with mapped physical fragments.
    pub fn with_sass(language: crate::language::sass::SassLanguage) -> Self {
        Self::with_stylesheet(language.physical_grammar())
    }

    fn with_stylesheet(grammar: crate::language::template_mixed::Grammar) -> Self {
        Self::new_with_fragments(move |s, r, f| {
            let mut job = crate::language::css::timed::mounted_job(grammar.clone(), s, r, f)?;
            job.advance(usize::MAX, usize::MAX)
                .map(|s| Arc::new(s.output.expect("complete stylesheet mount").tree))
                .map_err(|e| e.map_offset(|at| at + r[0].start))
        })
    }

    /// Parse a configured Go body with the selected ranges and mapped fragments.
    pub fn with_go(language: crate::language_data::GoLanguage) -> Self {
        Self::new_with_fragments(move |source, ranges, fragments| {
            let mut job = language.mounted_job(source, ranges, fragments)?;
            job.advance(usize::MAX, usize::MAX)
                .map(|step| Arc::new(step.output.expect("complete Go mount").tree))
                .map_err(|e| e.map_offset(|at| at + ranges[0].start))
        })
    }

    /// Parse the configured Java body with mapped physical fragments. A strict
    /// failure reports the absolute UTF-16 position in the wrapper document.
    pub fn with_java(language: crate::language_data::JavaLanguage) -> Self {
        Self::new_with_fragments(move |source, ranges, fragments| {
            let mut job = language.parse_job_utf16_ranges(source.to_vec(), ranges)?;
            job.use_mounted_fragments(crate::language::body_fragments::physical_gaps(
                fragments,
                ranges[0].start,
            ));
            job.advance(usize::MAX, usize::MAX)
                .map(|step| Arc::new(step.output.expect("complete Java mount").tree))
        })
    }

    /// Parse the Rust body using fragments mapped through the wrapper's edits.
    pub fn with_rust(language: crate::language_data::RustLanguage) -> Self {
        Self::new_with_fragments(move |source, ranges, fragments| {
            let mut job = language.parse_job_utf16_ranges(source.to_vec(), ranges)?;
            job.use_mounted_fragments(crate::language::body_fragments::physical_gaps(
                fragments,
                ranges[0].start,
            ));
            job.advance(usize::MAX, usize::MAX)
                .map(|step| Arc::new(step.output.expect("complete Rust mount").tree))
        })
    }

    /// Use the configured WAST parser and pass mapped fragments on edits.
    pub fn with_wast(language: crate::language_data::WastLanguage) -> Self {
        Self::new_with_fragments(move |s, r, f| language.parse_mount(s, r, f).map(Arc::new))
    }

    /// Use the configured YAML body parser with physical fragments. The
    /// optional header retains the independent stock YAML configuration.
    pub fn with_yaml(language: YamlLanguage) -> Self {
        Self::new_with_fragments(move |s, r, fragments| {
            let mut job = language.parse_job_utf16_ranges(s.to_vec(), r)?;
            let origin = r[0].start;
            job.mount_fragments(fragments, origin);
            job.advance(usize::MAX, usize::MAX)
                .map(|step| Arc::new(step.output.expect("complete YAML mount").tree))
                .map_err(|error| error.map_offset(|at| at + origin))
        })
    }

    /// Use the configured XML parser and pass mapped fragments on edits.
    pub fn with_xml(language: crate::language_data::XmlLanguage) -> Self {
        Self::new_with_fragments(move |s, r, f| language.parse_mount(s, r, f).map(Arc::new))
    }

    /// Use this YAML header parser and its configured node properties.
    pub fn with_header(
        header: YamlLanguage,
        content: impl Fn(&[u16]) -> Result<SyntaxTree, ParseError> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(Parsers {
            header,
            content: Box::new(move |source, ranges, _| {
                contiguous_body(source, ranges, &content).map(Arc::new)
            }),
        }))
    }

    /// Install a body parser that can inspect the outer input and its selected
    /// ranges. Its tree is local to the mount; parse errors use input offsets.
    pub fn new_ranged(
        content: impl Fn(&[u16], &[Range<usize>]) -> Result<SyntaxTree, ParseError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self(Arc::new(Parsers {
            header: yaml_language().clone(),
            content: Box::new(move |s, r, _| content(s, r).map(Arc::new)),
        }))
    }

    /// Pass unchanged spans from the previous attachment to a ranged body parser.
    /// The parser may use a fragment only if its configuration, lookahead, and
    /// context still match. A parser that inspects the header must check it again.
    /// Return a shared tree to reuse a complete body without copying it.
    pub fn new_with_fragments(
        content: impl Fn(
            &[u16],
            &[Range<usize>],
            &[BodyFragment<'_>],
        ) -> Result<Arc<SyntaxTree>, ParseError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self(Arc::new(Parsers {
            header: yaml_language().clone(),
            content: Box::new(move |s, ranges, previous| {
                // Attachments parse a complete document, hence a contiguous body.
                let fragments = previous.map_or_else(Vec::new, |(old, changes)| {
                    old.direct_mounts()
                        .filter(|(name, _)| *name == "Body")
                        .flat_map(|(_, m)| body_fragments(m, &ranges[0], changes))
                        .collect()
                });
                content(s, ranges, &fragments)
            }),
        }))
    }

    /// Track syntax, positional root data, highlights, and direct-mount folds
    /// in the winning wrapper. Indentation uses the direct mounts' LR rules
    /// with absolute UTF-16 positions. A separately installed bracket input
    /// handler can use the mounted syntax for quote decisions.
    ///
    /// Bracket queries use marked siblings and compare node types for plain
    /// candidates. A plain pair can cross mounts when both share a node type.
    /// Results use document UTF-16 positions.
    ///
    /// Parser errors reject the transaction without publishing a new tree.
    pub fn extension(&self) -> Extension {
        self.install(None)
    }

    fn install(&self, worker: Option<worker::Config>) -> Extension {
        static METADATA: LazyLock<Extension> = LazyLock::new(unit_language::metadata_provider);
        static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
            fold_syntax_provider(|state| {
                yaml_frontmatter_syntax_utf16(state)
                    .expect("resolved YAML front matter unit syntax")
                    .map(|syntax| syntax as Arc<dyn FoldSyntax>)
            })
        });
        static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
            indent_syntax_provider(|state| {
                yaml_frontmatter_syntax_utf16(state)
                    .expect("resolved YAML front matter unit syntax")
                    .map(|syntax| syntax as Arc<dyn IndentSyntax>)
            })
        });
        Extension::group([
            unit_language::register_frontmatter(PARSER.of(Install {
                parsers: self.0.clone(),
                worker,
            })),
            METADATA.clone(),
            FOLDS.clone(),
            INDENTATION.clone(),
            unit_bracket_provider(),
            unit_quote_provider(),
        ])
    }
}

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*ATTACHED).into()
}

#[derive(Clone)]
struct Install {
    parsers: Arc<Parsers>,
    worker: Option<worker::Config>,
}
static PARSER: LazyLock<Facet<Install, Option<Install>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&Install]| inputs.first().map(|input| (**input).clone()))
});

pub(in crate::language) struct Attachment {
    worker: Option<worker::Attached>,
    parsers: Arc<Parsers>,
    pub(in crate::language) syntax: Arc<YamlUnitFrontmatter>,
    // The direct CSS body has no standalone CSS syntax field. Cache large
    // variable lists on the attachment that owns the mounted tree instead.
    pub(in crate::language) css_variables: OnceLock<CssOptions>,
}

fn active_parser(state: &StateContext<'_>) -> Result<Option<Install>, ConfigurationError> {
    if unit_language::frontmatter_is_active(state)? {
        Ok(state.facet(&PARSER)?.as_ref().clone())
    } else {
        Ok(None)
    }
}

fn parse_attached(
    text: &Text,
    parsers: Arc<Parsers>,
    previous: Option<(&YamlUnitFrontmatter, &ChangeDesc)>,
) -> Result<Arc<Attachment>, ConfigurationError> {
    let source = text.to_units();
    let syntax = YamlUnitFrontmatter::parse_with_header(
        &source,
        std::slice::from_ref(&(0..source.len())),
        |s, r| {
            // An attached header is contiguous and reads only selected units.
            // Reuse only when one unchanged span covers its exact extent.
            if let Some((old, changes)) = previous
                && let Some(header) = &old.header
                && let [range] = r
                && changes.gaps().any(|(a, b)| {
                    a.start <= header.range.start
                        && a.end >= header.range.end
                        && b.start + (header.range.start - a.start) == range.start
                        && header.range.len() == range.len()
                })
            {
                return Ok(header.tree.clone());
            }
            parsers.header.parse_utf16_ranges(s, r).map(Arc::new)
        },
        |s, r| (parsers.content)(s, r, previous),
    )
    .map_err(ConfigurationError::StrictSyntax)?;
    Ok(Arc::new(Attachment {
        worker: None,
        parsers,
        syntax: Arc::new(syntax),
        css_variables: OnceLock::new(),
    }))
}

static ATTACHED: LazyLock<StateField<Option<Arc<Attachment>>>> = LazyLock::new(|| {
    StateField::new(
        |state| {
            active_parser(state)?
                .map(|config| match config.worker {
                    Some(worker) => worker.initial(config.parsers, state.text()),
                    None => parse_attached(state.text(), config.parsers, None),
                })
                .transpose()
        },
        |old: &Option<Arc<Attachment>>, update| {
            let state = update.state();
            let Some(Install { parsers, worker }) = active_parser(state)? else {
                return Ok(None);
            };
            let same = old
                .as_ref()
                .filter(|old| Arc::ptr_eq(&old.parsers, &parsers));
            if let Some(config) = worker {
                if let Some(old) = same
                    && let Some(attached) = &old.worker
                    && attached.same(&config)
                {
                    return attached.update(old, update).map(Some);
                }
                return config.initial(parsers, state.text()).map(Some);
            }
            let same = same.filter(|old| old.worker.is_none());
            if update.changes().is_empty() && same.is_some() {
                return Ok(old.clone());
            }
            let previous = same.map(|old| (old.syntax.as_ref(), update.changes()));
            parse_attached(state.text(), parsers, previous).map(Some)
        },
    )
});

/// Read the retained wrapper and its direct mounts, if this attachment won.
pub fn yaml_frontmatter_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<YamlUnitFrontmatter>>, ConfigurationError> {
    Ok(state
        .field(&ATTACHED)?
        .and_then(|value| value.as_ref().as_ref().map(|a| a.syntax.clone())))
}

pub(in crate::language) fn attachment(
    state: &EditorState,
) -> Result<Option<Arc<Attachment>>, ConfigurationError> {
    Ok(state
        .field(&ATTACHED)?
        .and_then(|value| value.as_ref().clone()))
}

pub(crate) fn data_at(
    state: &StateContext<'_>,
    position: usize,
    side: f64,
) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
    let value = state.field(&ATTACHED)?;
    let Some(wrapper) = value.as_deref().and_then(Option::as_ref).map(|a| &a.syntax) else {
        return Ok(Vec::new());
    };
    let Some(mount) = wrapper.mount_at_numeric_side(position, side) else {
        return Ok(Vec::new());
    };
    let Some(facet) = mount.data_facet() else {
        return Ok(Vec::new());
    };
    let mut base = facet.read_utf16(state)?;
    let Some(root) = mount
        .tree
        .root_at(mount.range.start)
        .filter(|root| root.range() == mount.range)
    else {
        return Ok(base);
    };
    let is_wast = root.language_id() == Some(NativeLanguage::Wast.into());
    let is_jsx = [false, true].into_iter().any(|typescript| {
        root.language_id()
            == Some(
                NativeLanguage::Javascript(JavascriptOptions {
                    jsx: true,
                    typescript,
                })
                .into(),
            )
    });
    if !is_wast && !is_jsx {
        return Ok(base);
    }
    // The pin resolves against host positions after subtracting the body
    // origin. Unlike an overlay, a direct mount can exit to its parent.
    let lookup = || {
        let outer = UnitNode::frontmatter(wrapper);
        let Some(at) = position.checked_sub(mount.range.start) else {
            return outer.syntax_in_source();
        };
        let inner = UnitNode::unmounted(root);
        let start = if inner.holds_for_numeric_resolve(at, side) {
            inner
        } else {
            outer
        };
        start.resolve_numeric_root(at, side).syntax_in_source()
    };
    if is_wast {
        return wast_sublanguage_data_utf16(root, state, base, lookup);
    }
    let cold = position
        .checked_sub(mount.range.start)
        .and_then(|at| cold_jsx_at(&mount.tree, UnitNode::unmounted(root), at, side));
    if cold.unwrap_or_else(|| lookup().name().starts_with("JSX")) {
        base.insert(0, jsx_data_utf16());
    }
    Ok(base)
}

fn parse_mount(
    source: &[u16],
    ranges: &[Range<usize>],
    range: Range<usize>,
    parse: impl FnOnce(&[u16], &[Range<usize>]) -> Result<Arc<SyntaxTree>, ParseError>,
) -> Result<FrontmatterMount, ParseError> {
    let origin = ranges.first().map_or(0, |r| r.start);
    let selected = selected_ranges(ranges, origin + range.start..origin + range.end);
    let tree = if selected.is_empty() {
        parse(&[], std::slice::from_ref(&(0..0)))?
    } else {
        parse(source, &selected)?
    };
    Ok(FrontmatterMount { range, tree })
}

fn selected_ranges(ranges: &[Range<usize>], absolute: Range<usize>) -> Vec<Range<usize>> {
    ranges
        .iter()
        .filter_map(|r| {
            let span = absolute.start.max(r.start)..absolute.end.min(r.end);
            (!span.is_empty()).then_some(span)
        })
        .collect()
}

fn contiguous_body(
    source: &[u16],
    ranges: &[Range<usize>],
    parse: impl FnOnce(&[u16]) -> Result<SyntaxTree, ParseError>,
) -> Result<SyntaxTree, ParseError> {
    let [range] = ranges else {
        unreachable!("whole-document direct mount")
    };
    parse(&source[range.clone()]).map_err(|error| error.map_offset(|pos| range.start + pos))
}
