use std::sync::Arc;

use crate::{
    Assoc,
    language::{lezer::LrUnitIndent, utf16::is_indent_whitespace},
};

use super::tables;

enum Rule {
    If,
    Try,
    Label,
    Case,
    Block,
    Statement,
}

// The indentNodeProp rules from @codemirror/lang-cpp 6.0.3.
pub(super) fn stock_strategy(term: u16, name: &str) -> Option<LrUnitIndent> {
    let rule = match name {
        "BlockComment" => return Some(Arc::new(|_| None)),
        "IfStatement" => Rule::If,
        "TryStatement" => Rule::Try,
        "LabeledStatement" => Rule::Label,
        "CaseStatement" => Rule::Case,
        "CompoundStatement" => Rule::Block,
        _ if tables::STATEMENTS.contains(&term) => Rule::Statement,
        _ => return None,
    };
    Some(Arc::new(move |cx| {
        let context = cx.context();
        let after = context.text_after_pos(cx.position(), Assoc::After)?;
        let start = after
            .iter()
            .take_while(|&&unit| is_indent_whitespace(unit))
            .count();
        let trimmed = &after[start..];
        let brace = trimmed.first() == Some(&0x7b);
        let flat = match rule {
            Rule::If => brace || starts_word(trimmed, b"else"),
            // The word boundary in the pinned regexp also applies to `{`.
            Rule::Try => starts_word(trimmed, b"catch") || (brace && is_word_unit(trimmed.get(1))),
            Rule::Label => true,
            Rule::Case => false,
            Rule::Block => {
                let node = cx.node();
                let closed = trimmed.first() == Some(&0x7d);
                // childAfter(node.from) skips a zero-width missing opener.
                if let Some(open) = node
                    .children()
                    .find(|child| child.range().end > node.range().start)
                {
                    return cx.delimited_indent(open, closed);
                }
                closed
            }
            Rule::Statement => after.first() == Some(&0x7b),
        };
        Some(
            cx.base_indent()?
                .saturating_add(if flat { 0 } else { context.unit() }),
        )
    }))
}

fn starts_word(text: &[u16], word: &[u8]) -> bool {
    text.get(..word.len()).is_some_and(|prefix| {
        prefix
            .iter()
            .copied()
            .eq(word.iter().copied().map(u16::from))
            && !is_word_unit(text.get(word.len()))
    })
}

fn is_word_unit(unit: Option<&u16>) -> bool {
    matches!(unit, Some(0x30..=0x39 | 0x41..=0x5a | 0x5f | 0x61..=0x7a))
}
