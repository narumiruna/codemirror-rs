use codemirror_state::utf16::{ChangeDesc, Text};

use super::SyntaxTree;
use crate::{ParseError, Parser};

impl Parser {
    /// Parse an accepted edit using physical fragments from its previous tree.
    /// The source, old text and changes use UTF-16 coordinates.
    #[doc(hidden)]
    pub fn parse_lezer_unit_attachment(
        &self,
        input: &[u16],
        strict: bool,
        previous: Option<(&SyntaxTree, &Text, &ChangeDesc)>,
    ) -> Result<SyntaxTree, ParseError> {
        if !self.forward_unit_fragments {
            return self.parse_dfa_utf16(input, strict);
        }
        let gaps = previous
            .filter(|(_, before, changes)| {
                before.len() == changes.length() && input.len() == changes.new_length()
            })
            .into_iter()
            .flat_map(|(tree, _, changes)| changes.gaps().map(move |(old, new)| (tree, old, new)));
        self.parse_forward_unit_fragments(input, strict, gaps, [false; 2])
    }
}
