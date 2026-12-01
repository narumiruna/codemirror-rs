use std::ops::Range;

use crate::{
    language::{angular::AngularNode, javascript::JavascriptNode, lezer::SyntaxNode},
    language_data::{HtmlProjection, NativeSyntax},
};

use super::{PathSite, html_path, mounted_path, next_layer};

pub(super) fn path(
    syntax: &NativeSyntax,
    project: &impl Fn(Range<usize>) -> Range<usize>,
    contains: &impl Fn(&Range<usize>) -> bool,
    site: PathSite,
) -> (Vec<Range<usize>>, bool) {
    let template = match syntax {
        NativeSyntax::Angular(doc) => {
            let host = html_path(doc.html(), doc.mounts(), project, contains);
            let Some(region) = doc
                .regions()
                .iter()
                .find(|region| contains(&project(region.root().range())))
            else {
                return (host, false);
            };
            let mut region_path = mounted_path(
                region.root(),
                AngularNode::range,
                AngularNode::children,
                project,
                contains,
            );
            if let Some(script) = region
                .scripts()
                .iter()
                .find(|script| contains(&project(script.range())))
            {
                let start = script.range().start;
                region_path.extend(mounted_path(
                    script.document().root(),
                    JavascriptNode::range,
                    JavascriptNode::children,
                    |range| project(start + range.start..start + range.end),
                    contains,
                ));
            }
            return (merged(host, region_path), false);
        }
        NativeSyntax::Vue(doc) => {
            let host = html_path(doc.host(), doc.mounts(), project, contains);
            let mut region_path = doc
                .template_syntax()
                .iter()
                .find_map(|(start, tree)| {
                    let root = tree.root();
                    let map = |range: Range<usize>| project(start + range.start..start + range.end);
                    contains(&map(root.range())).then(|| {
                        mounted_path(root, SyntaxNode::range, SyntaxNode::children, map, contains)
                    })
                })
                .unwrap_or_default();
            if let Some(script) = doc
                .expressions()
                .iter()
                .find(|script| contains(&project(script.range())))
            {
                let start = script.range().start;
                region_path.extend(mounted_path(
                    script.document().root(),
                    JavascriptNode::range,
                    JavascriptNode::children,
                    |range| project(start + range.start..start + range.end),
                    contains,
                ));
            }
            return (merged(host, region_path), false);
        }
        NativeSyntax::Jinja(doc) => mounted_path(
            doc.root(),
            |node| node.range(),
            |node| node.children(),
            project,
            contains,
        ),
        NativeSyntax::Liquid(doc) => mounted_path(
            doc.root(),
            |node| node.range(),
            |node| node.children(),
            project,
            contains,
        ),
        NativeSyntax::Php(doc) => mounted_path(
            doc.root(),
            |node| node.range(),
            |node| node.children(),
            project,
            contains,
        ),
        _ => unreachable!("only template syntax uses this path"),
    };
    let (at, side) = match site {
        PathSite::Standalone(at, side) | PathSite::Mounted(Some((at, side))) => (at, side),
        PathSite::Mounted(None) => return (template, false),
    };
    let Some(html) = HtmlProjection::new(syntax) else {
        return (template, false);
    };
    let enters_overlay = html.contains(at, side);
    if !enters_overlay && matches!(site, PathSite::Mounted(_)) {
        return (template, false);
    }
    let html_path = html_path(
        html.document,
        html.document.mounts(),
        &|range| html.selection_bounds(range).map(project).unwrap_or(0..0),
        contains,
    );
    if enters_overlay && !html_path.is_empty() {
        // Starting inside the nested HTML overlay ends the pinned stack at
        // the template root, not at the outer Markdown document.
        (merged(template, html_path), true)
    } else {
        // A covering HTML node can still enclose a gap in its input. Prefer
        // the template at the caret, but retain the enclosing HTML nodes.
        (merged(html_path, template), false)
    }
}

fn merged(mut outer: Vec<Range<usize>>, mut inner: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut path: Vec<_> =
        std::iter::from_fn(|| next_layer(&mut outer, &mut inner, true)).collect();
    path.reverse();
    path
}
