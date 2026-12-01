use std::ops::Range;

use crate::{
    Assoc, EditorState, autocomplete::brackets::CloseBracketSyntax, language_data::NativeSyntax,
};

use super::{
    super::{
        brackets::{
            BracketConfig, BracketDirection, BracketDirection::Forward, BracketMatch,
            bracket_pairs, directional_bracket_near, match_configured_editor_text,
        },
        lezer::{CLOSED_BY, LrParseOutput, LrPublication, LrSyntaxNode, match_lr_marked},
        line_projection::splits_crlf,
        markdown::markdown_snapshot,
        yaml::frontmatter_language::YamlFrontmatterDocument,
    },
    JsonDocument,
};

/// Return a verified JSON gap from the YAML front matter body or a Markdown
/// fence. The whole gap must be in one source segment. This does no parse work.
pub fn mounted_bracket_gap(state: &EditorState, at: usize) -> Option<Range<usize>> {
    if !state.text().is_char_boundary(at) || splits_crlf(state.text().as_str(), at) {
        return None;
    }
    if let Some(snapshot) = YamlFrontmatterDocument::state_snapshot(state)
        && let Some(document) = &*snapshot
        && let NativeSyntax::Json(body) = document.body()
    {
        let origin = document.body_range().start;
        let gap = body.bracket_gap_for_indent(at.checked_sub(origin)?)?;
        return Some(origin + gap.start..origin + gap.end);
    }
    let snapshot = markdown_snapshot(state)?;
    snapshot.markdown_mounts().find_map(|mount| {
        let NativeSyntax::Json(doc) = mount.syntax() else {
            return None;
        };
        let map = mount.source_map();
        let (segment, local) = map
            .segment_at(at, Assoc::After)
            .or_else(|| map.segment_at(at, Assoc::Before))?;
        let gap = doc.bracket_gap_for_indent(local + (at - segment.start))?;
        if gap.start < local || gap.end - local > segment.len() {
            return None;
        }
        Some(segment.start + (gap.start - local)..segment.start + (gap.end - local))
    })
}

/// Return the gap between adjacent verified JSON delimiters in the
/// published viewport syntax. A staged parse does not supply a gap.
pub fn viewport_bracket_gap(state: &EditorState, at: usize) -> Option<Range<usize>> {
    let (doc, output) = LrPublication::json_document(state)?;
    doc.covered_bracket_gap(at, |pos| output.covers(pos, state.text().len()))
}

pub(crate) fn published_quote_syntax(
    state: &EditorState,
    use_syntax: &mut dyn FnMut(&dyn CloseBracketSyntax),
) {
    if let Some((doc, output)) = LrPublication::json_document(state) {
        use_syntax(&QuoteSyntax {
            doc,
            origin: 0,
            output: Some(output),
        });
    }
}

struct QuoteSyntax<'a> {
    doc: &'a JsonDocument,
    origin: usize,
    output: Option<&'a LrParseOutput>,
}

impl QuoteSyntax<'_> {
    fn covers(&self, at: usize) -> bool {
        self.output
            .is_none_or(|output| output.covers(at, self.doc.text().len()))
    }

    fn covered_node(&self, node: usize) -> Option<usize> {
        self.covers(self.doc.range(node).end).then_some(node)
    }
}

impl CloseBracketSyntax for QuoteSyntax<'_> {
    fn resolve(&self, pos: usize, side: Option<Assoc>) -> Option<usize> {
        let at = pos.checked_sub(self.origin)?;
        if !self.covers(at) || splits_crlf(self.doc.text().as_str(), at) {
            return None;
        }
        self.covered_node(self.doc.resolve(at, side)?)
    }

    fn range(&self, node: usize) -> std::ops::Range<usize> {
        let mut range = self.doc.range(node);
        if let Some(output) = self.output {
            range.end = range.end.min(output.parsed_to);
        }
        self.origin + range.start..self.origin + range.end
    }

    fn parent(&self, node: usize) -> Option<usize> {
        // The parent of a covered token can be an unfinished container.
        self.doc.parent(node)
    }

    fn first_child(&self, node: usize) -> Option<usize> {
        self.covered_node(self.doc.first_child(node)?)
    }
}

impl JsonDocument {
    pub(crate) fn bracket_gap_for_indent(&self, at: usize) -> Option<Range<usize>> {
        self.covered_bracket_gap(at, |_| true)
    }

    fn covered_bracket_gap(
        &self,
        at: usize,
        covers: impl Fn(usize) -> bool,
    ) -> Option<Range<usize>> {
        if !covers(at) || splits_crlf(self.text().as_str(), at) {
            return None;
        }
        let node = self.node_at(at, None)?;
        let before = node
            .children()
            .rev()
            .find(|child| child.range().start < at)?;
        let after = node.children().find(|child| child.range().end > at)?;
        let gap = before.range().end..after.range().start;
        let closes = before.node_type().prop(&CLOSED_BY)?;
        (gap.start <= at
            && at <= gap.end
            && covers(after.range().end)
            && closes.iter().any(|name| name == after.node_type().name()))
        .then_some(gap)
    }

    /// Adapt the body tree for quote input in a host document at `origin`.
    pub fn quote_syntax_in(&self, origin: usize) -> impl CloseBracketSyntax + '_ {
        QuoteSyntax {
            doc: self,
            origin,
            output: None,
        }
    }

    /// Match at this UTF-8 caret with default editor options and the current
    /// grammar's bracket roles and handles. Return `None` for a caret inside
    /// a UTF-8 scalar or CRLF.
    pub fn bracket_near(&self, head: usize) -> Option<BracketMatch> {
        self.bracket_near_with_config(head, BracketConfig::default())
    }

    /// Find a bracket next to this UTF-8 caret using explicit matching options.
    /// Grammar delimiters take precedence over configured text pairs. The
    /// distance limit applies only to plain scans and counts logical UTF-16 units.
    pub fn bracket_near_with_config(
        &self,
        head: usize,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        directional_bracket_near(
            self.text().as_str(),
            head,
            config.after_cursor,
            |pos, dir| self.match_bracket_at(pos, dir, config),
        )
    }

    /// Match from this UTF-8 byte position and direction. `after_cursor`
    /// applies only to caret queries. Positions inside CRLF return `None`.
    pub fn match_bracket_at(
        &self,
        pos: usize,
        direction: BracketDirection,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        let source = self.text().as_str();
        if splits_crlf(source, pos) {
            return None;
        }
        let side = if direction == Forward {
            Assoc::After
        } else {
            Assoc::Before
        };
        let start = self.node_at(pos, Some(side))?;
        if let Some(hit) = match_lr_marked(
            self.text(),
            LrSyntaxNode::json(start),
            pos,
            direction,
            bracket_pairs(config),
        ) {
            return Some(hit);
        }
        match_configured_editor_text(self.syntax_lines(), pos, direction, config, |at| {
            !splits_crlf(source, at)
                && !splits_crlf(source, at + 1)
                && self
                    .node_at(at, Some(Assoc::After))
                    .is_some_and(|candidate| candidate.kind() == start.kind())
        })
        .filter(|hit| !splits_crlf(source, hit.start.start) && !splits_crlf(source, hit.start.end))
    }
}
