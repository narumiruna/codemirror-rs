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
    Switch,
    Block,
    Statement,
}

// @codemirror/lang-java 6.0.2, dist/index.js: indentNodeProp.add.
pub(super) fn stock_strategy(term: u16, name: &str) -> Option<LrUnitIndent> {
    let rule = match name {
        "BlockComment" => return Some(Arc::new(|_| None)),
        "IfStatement" => Rule::If,
        "TryStatement" => Rule::Try,
        "LabeledStatement" => Rule::Label,
        "SwitchBlock" => Rule::Switch,
        "Block" => Rule::Block,
        _ if tables::STATEMENTS.contains(&term) => Rule::Statement,
        _ => return None,
    };
    Some(Arc::new(move |cx| {
        let context = cx.context();
        let after = context.text_after_pos(cx.position(), Assoc::After)?;
        let space = after
            .iter()
            .take_while(|&&unit| is_indent_whitespace(unit))
            .count();
        let trimmed = &after[space..];
        let closed = trimmed.starts_with(&[u16::from(b'}')]);
        let units = match rule {
            Rule::If => usize::from(
                !(trimmed.starts_with(&[u16::from(b'{')]) || starts_word(trimmed, b"else")),
            ),
            // The pinned word boundary also applies to the opening brace.
            Rule::Try => usize::from(
                !(starts_word(trimmed, b"catch")
                    || starts_word(trimmed, b"finally")
                    || (trimmed.starts_with(&[u16::from(b'{')]) && is_word_unit(trimmed.get(1)))),
            ),
            Rule::Label => 0,
            Rule::Switch if closed => 0,
            Rule::Switch if starts_word(trimmed, b"case") || starts_word(trimmed, b"default") => 1,
            Rule::Switch => 2,
            Rule::Block => {
                let node = cx.node();
                // childAfter(node.from) skips a zero-width missing opener.
                if let Some(open) = node
                    .children()
                    .find(|child| child.range().end > node.range().start)
                {
                    return cx.delimited_indent(open, closed);
                }
                usize::from(!closed)
            }
            Rule::Statement => usize::from(!after.starts_with(&[u16::from(b'{')])),
        };
        Some(
            cx.base_indent()?
                .saturating_add(context.unit().saturating_mul(units)),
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
