use std::sync::Arc;

use crate::{
    Assoc,
    language::{lezer::LrUnitIndent, utf16::is_indent_whitespace},
};

use super::tables;

#[derive(Clone, Copy)]
enum Rule {
    Comment,
    If,
    Label,
    Switch,
    Block,
    Statement,
}

pub(super) fn stock_strategy(term: u16, name: &str) -> Option<LrUnitIndent> {
    let rule = match name {
        "BlockComment" => Rule::Comment,
        "IfStatement" => Rule::If,
        "LabeledStatement" => Rule::Label,
        "SwitchBlock" | "SelectBlock" => Rule::Switch,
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
        let indent = match rule {
            Rule::Comment => return None,
            Rule::If => !trimmed.starts_with(&[u16::from(b'{')]) && !starts_word(trimmed, b"else"),
            Rule::Label => false,
            Rule::Switch => {
                !closed && !starts_word(trimmed, b"case") && !starts_word(trimmed, b"default")
            }
            Rule::Block => {
                let node = cx.node();
                // childAfter(node.from) skips a zero-width missing opener.
                if let Some(open) = node
                    .children()
                    .find(|child| child.range().end > node.range().start)
                {
                    return cx.delimited_indent(open, closed);
                }
                !closed
            }
            Rule::Statement => !after.starts_with(&[u16::from(b'{')]),
        };
        Some(
            cx.base_indent()?
                .saturating_add(if indent { context.unit() } else { 0 }),
        )
    }))
}

fn starts_word(text: &[u16], word: &[u8]) -> bool {
    text.get(..word.len()).is_some_and(|prefix| {
        prefix
            .iter()
            .copied()
            .eq(word.iter().copied().map(u16::from))
            && !matches!(
                text.get(word.len()),
                Some(0x30..=0x39 | 0x41..=0x5a | 0x5f | 0x61..=0x7a)
            )
    })
}
