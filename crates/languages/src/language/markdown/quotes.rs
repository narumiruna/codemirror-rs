use std::ops::Range;

use crate::{
    Assoc, Extension, Precedence, Text,
    autocomplete::brackets::{CloseBracketSyntax, close_bracket_syntax_provider},
    language_data::{NativeSyntax, SupportedDocument},
};

use super::{MarkdownSourceMap, markdown_snapshot};

pub(super) fn extension() -> Extension {
    close_bracket_syntax_provider(|state, visit| {
        if let Some(snapshot) = markdown_snapshot(state) {
            visit(&MountedQuotes::new(&snapshot));
        }
    })
    .with_precedence(Precedence::Lowest)
}

struct MountedQuotes<'a> {
    source: &'a Text,
    bodies: Vec<Body<'a>>,
}

struct Body<'a> {
    doc: &'a dyn CloseBracketSyntax,
    map: MarkdownSourceMap<'a>,
    start: usize,
}

impl<'a> MountedQuotes<'a> {
    fn new(snapshot: &'a SupportedDocument) -> Self {
        let mut start = 0;
        let bodies = snapshot
            .markdown_mounts()
            .filter_map(|mount| {
                let (doc, node_count): (&dyn CloseBracketSyntax, _) = match mount.syntax() {
                    NativeSyntax::Json(doc) => (doc, doc.nodes().len()),
                    NativeSyntax::Python(doc) => (doc, doc.nodes().len()),
                    NativeSyntax::LezerGrammar(doc) if mount.source_ranges().len() == 1 => {
                        (doc, doc.nodes().len())
                    }
                    _ => return None,
                };
                let body = Body {
                    doc,
                    map: mount.source_map(),
                    start,
                };
                start += node_count;
                Some(body)
            })
            .collect();
        Self {
            source: snapshot.text(),
            bodies,
        }
    }

    fn body(&self, node: usize) -> (&Body<'a>, usize) {
        // Assign disjoint node ID ranges to distinct fences.
        let body = &self.bodies[self.bodies.partition_point(|body| body.start <= node) - 1];
        (body, node - body.start)
    }
}

impl CloseBracketSyntax for MountedQuotes<'_> {
    fn resolve(&self, pos: usize, side: Option<Assoc>) -> Option<usize> {
        // An indexed line may have content CR immediately before its stored LF.
        if !self.source.is_char_boundary(pos) || self.source.splits_raw_crlf(pos) {
            return None;
        }
        let direction = side.unwrap_or(Assoc::After);
        self.bodies.iter().find_map(|body| {
            let (range, start) = body.map.segment_at(pos, direction)?;
            let at = start + (pos - range.start);
            body.doc.resolve(at, side).map(|node| body.start + node)
        })
    }

    fn range(&self, node: usize) -> Range<usize> {
        let (body, node) = self.body(node);
        let range = body.doc.range(node);
        body.map.source_offset(range.start)..body.map.source_offset(range.end)
    }

    fn parent(&self, node: usize) -> Option<usize> {
        let (body, node) = self.body(node);
        body.doc.parent(node).map(|node| body.start + node)
    }

    fn first_child(&self, node: usize) -> Option<usize> {
        let (body, node) = self.body(node);
        body.doc.first_child(node).map(|node| body.start + node)
    }
}
