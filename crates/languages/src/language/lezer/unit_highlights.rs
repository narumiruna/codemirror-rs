use std::{iter, ops::Range, sync::Arc};

use crate::{
    ConfigurationError,
    language::{
        HighlightContext, HighlightSpan,
        angular::{AngularUnitSyntax, angular_syntax_utf16},
        html::HtmlUnitSyntax,
        markdown::{MarkdownUnitSyntax, markdown_syntax_utf16},
        unit_language::{self, UnitSyntax},
        yaml::frontmatter_language::utf16::yaml_frontmatter_syntax_utf16,
    },
    language_data::NativeLanguage,
    utf16::EditorState,
};

use super::{ConfiguredHighlights, StyledNode, SyntaxTree, UnitNode};

struct Scope {
    range: Range<usize>,
    context: Option<HighlightContext>,
    mounts: Vec<Scope>,
}

impl Scope {
    fn new(range: Range<usize>, tree: &SyntaxTree) -> Option<Self> {
        (!range.is_empty()).then(|| Self {
            range,
            context: tree.highlight_context(),
            mounts: Vec::new(),
        })
    }
}

fn scope_at(
    mounts: &[Scope],
    default: Option<HighlightContext>,
    range: &Range<usize>,
) -> Option<HighlightContext> {
    let first = mounts.partition_point(|scope| scope.range.end < range.start);
    for scope in &mounts[first..] {
        if scope.range.start > range.end {
            break;
        }
        if scope.range.start <= range.start && range.end <= scope.range.end {
            return scope_at(&scope.mounts, scope.context, range);
        }
        if scope.range.start < range.end && range.start < scope.range.end {
            return None;
        }
    }
    default
}

enum Highlights {
    Lr(ConfiguredHighlights),
    Markdown(Arc<MarkdownUnitSyntax>),
}

impl Highlights {
    fn lr<'a>(root: impl StyledNode<'a>) -> Self {
        Self::Lr(ConfiguredHighlights::build(root))
    }

    fn clipped(&self, range: Range<usize>) -> impl Iterator<Item = HighlightSpan<'_>> {
        let (lr, markdown) = match self {
            Self::Lr(tags) => (Some(tags.clipped(range)), None),
            Self::Markdown(syntax) => (None, syntax.highlights(range)),
        };
        lr.into_iter()
            .flatten()
            .chain(markdown.into_iter().flatten())
    }
}

/// Configured syntax tags for one lossless editor snapshot.
/// Ranges count UTF-16 units. Callers supply style resolution and rendering.
pub struct UnitHighlightSnapshot {
    highlights: Highlights,
    disjoint_html: Option<Highlights>,
    host_scope: Option<(Range<usize>, HighlightContext)>,
    mount_scopes: Vec<Scope>,
    text_len: usize,
}

impl UnitHighlightSnapshot {
    /// Return the resolved tags clipped to the requested document range.
    /// An already published token can extend past the requested parse cutoff.
    /// Invalid document bounds return `None`.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        if range.start > range.end || range.end > self.text_len {
            return None;
        }
        let mut remaining = range;
        let mut overlays = self.disjoint_html.as_ref().map_or(&[][..], |_| {
            let first = self
                .mount_scopes
                .partition_point(|scope| scope.range.end <= remaining.start);
            &self.mount_scopes[first..]
        });
        // Build the HTML highlights once in document coordinates and publish
        // only the selected pieces. The host keeps its tags inside each gap.
        Some(
            iter::from_fn(move || {
                if remaining.is_empty() {
                    return None;
                }
                let (highlights, end) = match (overlays.split_first(), self.disjoint_html.as_ref())
                {
                    (Some((scope, rest)), Some(html)) if scope.range.start <= remaining.start => {
                        overlays = rest;
                        (html, scope.range.end.min(remaining.end))
                    }
                    (Some((scope, _)), _) => {
                        (&self.highlights, scope.range.start.min(remaining.end))
                    }
                    (None, _) => (&self.highlights, remaining.end),
                };
                let span = remaining.start..end;
                remaining.start = end;
                Some(highlights.clipped(span))
            })
            .flatten(),
        )
    }

    /// Read the root scope for a range contained in one published tree,
    /// including an untagged range. A range that crosses a mount boundary
    /// or extends beyond published syntax has no scope.
    pub fn highlight_context(&self, range: Range<usize>) -> Option<HighlightContext> {
        if range.start > range.end {
            return None;
        }
        let default = self
            .host_scope
            .as_ref()
            .filter(|(scope, _)| scope.start <= range.start && range.end <= scope.end)
            .map(|(_, context)| *context);
        scope_at(&self.mount_scopes, default, &range)
    }
}

fn html_scopes(html: &HtmlUnitSyntax) -> impl Iterator<Item = Scope> + '_ {
    html.mounts()
        .iter()
        .filter(|mount| !mount.range().is_empty())
        .filter_map(|mount| Scope::new(mount.range(), mount.tree()))
}

fn sparse_scope(span: &Range<usize>, root: UnitNode<'_>, tree: &SyntaxTree) -> Option<Scope> {
    let mut scope = Scope::new(span.clone(), tree)?;
    scope.mounts = root
        .sparse_html_mounts()
        .iter()
        .flat_map(|mount| {
            mount.included_ranges().iter().filter_map(move |part| {
                let range = span.start.max(part.start)..span.end.min(part.end);
                (!range.is_empty())
                    .then(|| Scope::new(range, mount.tree()))
                    .flatten()
            })
        })
        .collect();
    Some(scope)
}

fn angular_highlights(angular: &AngularUnitSyntax) -> UnitHighlightSnapshot {
    let host = angular.host();
    let root = UnitNode::angular(angular);
    let mut mount_scopes: Vec<_> = html_scopes(host).collect();
    mount_scopes.extend(angular.regions().iter().filter_map(|region| {
        let mut scope = Scope::new(region.range(), region.tree())?;
        scope.mounts = region
            .scripts()
            .iter()
            .filter(|script| !script.range().is_empty())
            .filter_map(|script| Scope::new(script.range(), script.tree()))
            .collect();
        Some(scope)
    }));
    mount_scopes.sort_unstable_by_key(|scope| scope.range.start);
    UnitHighlightSnapshot {
        highlights: Highlights::lr(root),
        disjoint_html: None,
        host_scope: host
            .tree()
            .highlight_context()
            .map(|scope| (root.range(), scope)),
        mount_scopes,
        text_len: host.text().len(),
    }
}

/// Parse independent UTF-16 text with the active parser and its configured mounts.
/// Only parser fields are installed. This does not read, advance, or update the
/// draft's published syntax, even when the active parser uses a viewport worker.
pub fn parse_unit_highlights(
    state: &EditorState,
    units: &[u16],
) -> Result<Option<UnitHighlightSnapshot>, crate::EditError> {
    let Some(parser) = unit_language::independent_parser(state)? else {
        return Ok(None);
    };
    // A literal LF in a stored line is a line break in the independent parser
    // input. Do not normalize CR or repair an unpaired surrogate.
    let lines: Vec<_> = units.split(|unit| *unit == u16::from(b'\n')).collect();
    let text = crate::utf16::Text::from_lines(&lines)?;
    let slice = EditorState::new_with_extensions(
        crate::utf16::TextInput::Text(&text),
        crate::utf16::EditorSelection::single(0, 0),
        parser,
    )?;
    Ok(unit_highlight_snapshot(&slice)?)
}

/// Build a retained highlighting snapshot from published LR or Markdown
/// syntax. This does not parse or read private viewport work. Retain the
/// result for repeated queries.
pub fn unit_highlight_snapshot(
    state: &EditorState,
) -> Result<Option<UnitHighlightSnapshot>, ConfigurationError> {
    if let Some(wrapper) = yaml_frontmatter_syntax_utf16(state)? {
        let mount_scopes = wrapper
            .mounts()
            .filter(|mount| !mount.range.is_empty())
            .filter_map(|mount| Scope::new(mount.range.clone(), &mount.tree))
            .collect();
        return Ok(Some(UnitHighlightSnapshot {
            highlights: Highlights::lr(UnitNode::frontmatter(&wrapper)),
            disjoint_html: None,
            host_scope: None,
            mount_scopes,
            text_len: state.text().len(),
        }));
    }
    if let Some(angular) = angular_syntax_utf16(state)? {
        return Ok(Some(angular_highlights(&angular)));
    }
    if let Some(markdown) = markdown_syntax_utf16(state)? {
        let mut mount_scopes: Vec<_> = markdown
            .highlight_overlays()
            .flat_map(|(ranges, root, tree)| {
                ranges
                    .iter()
                    .filter_map(move |span| sparse_scope(span, root, tree))
            })
            .collect();
        mount_scopes.sort_unstable_by_key(|scope| scope.range.start);
        let text_len = state.text().len();
        return Ok(Some(UnitHighlightSnapshot {
            highlights: Highlights::Markdown(markdown),
            disjoint_html: None,
            host_scope: Some((
                0..text_len,
                HighlightContext::new(NativeLanguage::Markdown.highlight_id()),
            )),
            mount_scopes,
            text_len,
        }));
    }
    Ok(unit_language::syntax(state)?.map(|syntax| {
        let tree = syntax.tree();
        let root = syntax.unit_root();
        let disjoint_html = match &syntax {
            UnitSyntax::Php(php) => php.base_overlay().map(|html| &html.syntax),
            UnitSyntax::Template(template) => template.base_overlay().map(|html| &html.syntax),
            _ => None,
        };
        let html = match &syntax {
            UnitSyntax::Html(html) => Some(html.as_ref()),
            UnitSyntax::Vue(vue) => Some(vue.host()),
            _ => None,
        };
        let mut mount_scopes: Vec<_> = html.into_iter().flat_map(html_scopes).collect();
        if let UnitSyntax::Vue(vue) = &syntax {
            for mount in vue
                .templates()
                .iter()
                .filter(|mount| !mount.range().is_empty())
            {
                if let Some(mut scope) = Scope::new(mount.range(), mount.tree()) {
                    scope.mounts = mount
                        .expressions()
                        .iter()
                        .filter(|expr| !expr.range().is_empty())
                        .filter_map(|expr| Scope::new(expr.range(), expr.tree()))
                        .collect();
                    mount_scopes.push(scope);
                }
            }
            mount_scopes.sort_unstable_by_key(|scope| scope.range.start);
        }
        if let Some(html) = disjoint_html {
            let root = UnitNode::sparse_html(html);
            mount_scopes.extend(
                html.ranges
                    .iter()
                    .filter_map(|range| sparse_scope(range, root, &html.tree)),
            );
        }
        UnitHighlightSnapshot {
            highlights: Highlights::lr(root),
            disjoint_html: disjoint_html.map(|html| Highlights::lr(UnitNode::sparse_html(html))),
            host_scope: tree.highlight_context().map(|scope| (root.range(), scope)),
            mount_scopes,
            text_len: state.text().len(),
        }
    }))
}
