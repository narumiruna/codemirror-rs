use crate::Assoc;

use super::{
    super::{
        brackets::{
            BracketConfig, BracketDirection, BracketMatch, bracket_pairs, directional_bracket_near,
            match_configured_editor_text,
        },
        lezer::{LrSyntaxNode, match_lr_marked},
        line_projection::splits_crlf,
    },
    YamlDocument,
};

impl YamlDocument {
    /// Find a bracket beside a caret using the configured roles and handles.
    /// Positions and returned ranges use original UTF-8 bytes. Return no match
    /// for a split CRLF or a tree without a verified path for editor services.
    pub fn bracket_near_with_config(
        &self,
        head: usize,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        directional_bracket_near(
            self.text().as_str(),
            head,
            config.after_cursor,
            |position, direction| self.match_bracket_at(position, direction, config),
        )
    }

    /// Match a bracket in one direction. Marked delimiters do not use the
    /// plain-text scan limit. Plain scans stay within one syntax type.
    pub fn match_bracket_at(
        &self,
        at: usize,
        direction: BracketDirection,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        let side = if direction == BracketDirection::Forward {
            Assoc::After
        } else {
            Assoc::Before
        };
        let node = self.bracket_node(at, side)?;
        if let Some(hit) = match_lr_marked(self.text(), node, at, direction, bracket_pairs(config))
        {
            return Some(hit);
        }
        match_configured_editor_text(self.syntax_lines(), at, direction, config, |pos| {
            self.bracket_node(pos, Assoc::After)
                .is_some_and(|other| node.same_syntax_type(other))
        })
        .filter(|hit| {
            !splits_crlf(self.text().as_str(), hit.start.start)
                && !splits_crlf(self.text().as_str(), hit.start.end)
        })
    }

    pub(in crate::language) fn bracket_node(
        &self,
        at: usize,
        side: Assoc,
    ) -> Option<LrSyntaxNode<'_>> {
        let root = LrSyntaxNode::yaml(self.service_root()?);
        let range = root.range();
        if !(range.start..=range.end).contains(&at)
            || !self.text().is_char_boundary(at)
            || splits_crlf(self.text().as_str(), at)
        {
            return None;
        }
        Some(match side {
            Assoc::After => root.resolve_at(at, true),
            Assoc::Before => root.resolve_before(at),
        })
    }
}
