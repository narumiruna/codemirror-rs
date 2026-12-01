use std::ops::Range;

use crate::{
    Assoc, EditorSelection, EditorState, Transaction,
    commands::{
        CommandResult,
        logical::{ParentResolution, choose_parent},
    },
    language::{
        css::CssNode,
        html::{HtmlDocument, HtmlEmbeddedDocument, HtmlMount, HtmlNode},
        javascript::JavascriptNode,
        less::LessNode,
        lezer::LrSyntaxNode,
        line_projection::splits_crlf,
        python::PythonNode,
        sass::SassNode,
        sql::SqlNode,
        wast::WastNode,
    },
    language_data::{NativeSyntax, attached_language_snapshot},
};

mod templates;

/// Expand through the current native program, stylesheet, template, or
/// stream-language syntax. Explicit syntax takes precedence and must match the
/// current text. This command does not parse or publish syntax. Other syntax
/// families and viewport publications have separate selection commands.
pub fn select_native_parent_syntax(
    state: &EditorState,
    explicit: Option<&NativeSyntax>,
) -> CommandResult {
    let tracked = explicit
        .is_none()
        .then(|| attached_language_snapshot(state))
        .flatten();
    let Some(syntax) = explicit.or_else(|| tracked.as_deref().map(|doc| doc.syntax())) else {
        return Ok(None);
    };
    if syntax.text() != state.text() {
        return Ok(None);
    }
    let Some(root) = SyntaxRoot::from_syntax(syntax) else {
        return Ok(None);
    };
    if matches!(root, SyntaxRoot::Lr(_) | SyntaxRoot::Wast(_)) {
        return Ok(None);
    }
    let text = state.text();
    let valid = |range: &Range<usize>| {
        text.is_valid_range(range.clone())
            && !splits_crlf(text.as_str(), range.start)
            && !splits_crlf(text.as_str(), range.end)
    };
    let start = state.selection();
    let selection = EditorSelection::new(
        start
            .ranges()
            .iter()
            .map(|&range| {
                let span = range.range();
                if !valid(&span) {
                    return range;
                }
                let at = span.start;
                let larger = |target: &Range<usize>| {
                    target.start <= at && span.end <= target.end && *target != span && valid(target)
                };
                choose_parent(&span, |side| {
                    let (path, _) = root.path(
                        &|range| range,
                        &|candidate| contains(at, side, candidate),
                        PathSite::Standalone(at, side),
                    );
                    let leaf = path
                        .iter()
                        .rev()
                        .find(|candidate| valid(candidate))
                        .cloned()
                        .or_else(|| Some(0..text.len()));
                    let larger = path.into_iter().skip(1).rev().find(larger);
                    ParentResolution { leaf, larger }
                })
                .map_or(range, |target| {
                    EditorSelection::undirectional_range(target.start, target.end)
                })
            })
            .collect(),
        start.main_index(),
    )?;
    Ok((&selection != start).then(|| {
        Transaction::default()
            .with_selection(selection)
            .with_user_event("select")
            .with_scroll_into_view()
    }))
}

pub(crate) fn contains(at: usize, side: Assoc, range: &Range<usize>) -> bool {
    match side {
        Assoc::Before => range.start < at && at <= range.end,
        Assoc::After => range.contains(&at),
    }
}

#[derive(Clone, Copy)]
pub(crate) enum PathSite {
    Standalone(usize, Assoc),
    Mounted(Option<(usize, Assoc)>),
}

#[derive(Clone, Copy)]
pub(crate) enum SyntaxRoot<'a> {
    Lr(LrSyntaxNode<'a>),
    Css(CssNode<'a>),
    Html(&'a HtmlDocument),
    Javascript(JavascriptNode<'a>),
    Less(LessNode<'a>),
    Python(PythonNode<'a>),
    Sass(SassNode<'a>),
    Sql(SqlNode<'a>),
    Stream(&'a NativeSyntax),
    Template(&'a NativeSyntax),
    Wast(WastNode<'a>),
}

impl<'a> SyntaxRoot<'a> {
    pub(crate) fn from_syntax(syntax: &'a NativeSyntax) -> Option<Self> {
        match syntax {
            NativeSyntax::Css(css) => Some(Self::Css(css.root())),
            NativeSyntax::Html(html) => Some(Self::Html(html)),
            NativeSyntax::Javascript(js) => Some(Self::Javascript(js.root())),
            NativeSyntax::Less(less) => Some(Self::Less(less.root())),
            NativeSyntax::Python(python) => Some(Self::Python(python.root())),
            NativeSyntax::Sass(sass) => Some(Self::Sass(sass.root())),
            NativeSyntax::Sql(sql) => Some(Self::Sql(sql.root())),
            NativeSyntax::Asn1(_) | NativeSyntax::Legacy(_) => Some(Self::Stream(syntax)),
            NativeSyntax::Angular(_)
            | NativeSyntax::Jinja(_)
            | NativeSyntax::Liquid(_)
            | NativeSyntax::Php(_)
            | NativeSyntax::Vue(_) => Some(Self::Template(syntax)),
            NativeSyntax::Wast(wast) => Some(Self::Wast(wast.root())),
            _ => syntax.lr_editor_root().map(Self::Lr),
        }
    }

    pub(crate) fn path(
        self,
        project: &impl Fn(Range<usize>) -> Range<usize>,
        contains: &impl Fn(&Range<usize>) -> bool,
        site: PathSite,
    ) -> (Vec<Range<usize>>, bool) {
        macro_rules! walk {
            ($root:expr, $node:ident) => {
                mounted_path($root, $node::range, $node::children, project, contains)
            };
        }
        let path = match self {
            Self::Lr(root) => walk!(root, LrSyntaxNode),
            Self::Css(root) => walk!(root, CssNode),
            Self::Html(html) => html_path(html, html.mounts(), project, contains),
            Self::Javascript(root) => walk!(root, JavascriptNode),
            Self::Less(root) => walk!(root, LessNode),
            Self::Python(root) => walk!(root, PythonNode),
            Self::Sass(root) => walk!(root, SassNode),
            Self::Sql(root) => walk!(root, SqlNode),
            Self::Stream(syntax) => stream_path(syntax, project, contains, site),
            Self::Template(syntax) => return templates::path(syntax, project, contains, site),
            Self::Wast(root) => walk!(root, WastNode),
        };
        (path, false)
    }
}

fn stream_path(
    syntax: &NativeSyntax,
    project: &impl Fn(Range<usize>) -> Range<usize>,
    contains: &impl Fn(&Range<usize>) -> bool,
    site: PathSite,
) -> Vec<Range<usize>> {
    let root = project(0..syntax.text().len());
    if !contains(&root) {
        return Vec::new();
    }
    let mut path = vec![root];
    let (at, side) = match site {
        PathSite::Standalone(at, side) | PathSite::Mounted(Some((at, side))) => (at, side),
        PathSite::Mounted(None) => return path,
    };
    let token = match syntax {
        NativeSyntax::Asn1(doc) => doc.token_range_at(at, side),
        NativeSyntax::Legacy(doc) => doc.token_range_at(at, side),
        _ => None,
    };
    path.extend(token.map(project).filter(contains));
    path
}

fn html_path<'a>(
    html: &'a HtmlDocument,
    mounts: impl IntoIterator<Item = &'a HtmlMount>,
    project: &impl Fn(Range<usize>) -> Range<usize>,
    contains: &impl Fn(&Range<usize>) -> bool,
) -> Vec<Range<usize>> {
    let mut path = mounted_path(
        html.root(),
        HtmlNode::range,
        HtmlNode::children,
        project,
        contains,
    );
    let Some(mount) = mounts
        .into_iter()
        .find(|mount| contains(&project(mount.range())))
    else {
        return path;
    };
    let start = mount.range().start;
    let project_child = |range: Range<usize>| project(start + range.start..start + range.end);
    let child = match mount.document() {
        HtmlEmbeddedDocument::Css(css) => mounted_path(
            css.root(),
            CssNode::range,
            CssNode::children,
            project_child,
            contains,
        ),
        HtmlEmbeddedDocument::Javascript(js) => mounted_path(
            js.root(),
            JavascriptNode::range,
            JavascriptNode::children,
            project_child,
            contains,
        ),
        HtmlEmbeddedDocument::Custom(_) => Vec::new(),
    };
    path.extend(child);
    path
}

pub(crate) fn next_layer(
    host: &mut Vec<Range<usize>>,
    inner: &mut Vec<Range<usize>>,
    inner_first: bool,
) -> Option<Range<usize>> {
    match (host.last(), inner.last()) {
        (Some(host_node), Some(inner_node)) => {
            let narrower = |a: &Range<usize>, b: &Range<usize>| a.start > b.start || a.end < b.end;
            // With overlapping nodes, the second layer wins if either edge
            // lies inside the first. Otherwise keep the layer at the caret.
            let pick_inner = if inner_first {
                !narrower(host_node, inner_node)
            } else {
                narrower(inner_node, host_node)
            };
            if pick_inner { inner.pop() } else { host.pop() }
        }
        (Some(_), None) => host.pop(),
        (None, Some(_)) => inner.pop(),
        (None, None) => None,
    }
}

fn mounted_path<N: Copy, I: Iterator<Item = N>>(
    mut node: N,
    range: impl Fn(N) -> Range<usize>,
    children: impl Fn(N) -> I,
    project: impl Fn(Range<usize>) -> Range<usize>,
    contains: impl Fn(&Range<usize>) -> bool,
) -> Vec<Range<usize>> {
    let mut path = Vec::new();
    let mut span = project(range(node));
    while contains(&span) {
        path.push(span);
        let Some((child, child_span)) = children(node).find_map(|child| {
            let span = project(range(child));
            contains(&span).then_some((child, span))
        }) else {
            break;
        };
        node = child;
        span = child_span;
    }
    path
}
