// Indentation strategies from @codemirror/lang-python 6.2.1 dist/index.js.
use std::sync::Arc;

use crate::{
    Assoc,
    language::{
        lezer::{GROUP, LrUnitIndent, LrUnitIndentContext, SyntaxNode},
        utf16::is_indent_whitespace,
    },
};

use super::unit_rows::trim_space;

#[derive(Clone, Copy)]
enum Rule {
    Body,
    MatchBody,
    Script,
    If,
    Loop,
    Try,
    Match,
    Delimited(u16),
    Member,
    String,
}

pub(super) fn strategy(name: &str) -> Option<LrUnitIndent> {
    use Rule::*;
    let rule = match name {
        "Body" => Body,
        "MatchBody" => MatchBody,
        "Script" => Script,
        "IfStatement" => If,
        "ForStatement" | "WhileStatement" => Loop,
        "TryStatement" => Try,
        "MatchStatement" => Match,
        "TupleExpression"
        | "ComprehensionExpression"
        | "ParamList"
        | "ArgList"
        | "ParenthesizedExpression" => Delimited(b')'.into()),
        "DictionaryExpression"
        | "DictionaryComprehensionExpression"
        | "SetExpression"
        | "SetComprehensionExpression" => Delimited(b'}'.into()),
        "ArrayExpression" | "ArrayComprehensionExpression" => Delimited(b']'.into()),
        "MemberExpression" => Member,
        "String" | "FormatString" => String,
        _ => return None,
    };
    Some(Arc::new(move |cx| rule.indentation(cx)))
}

impl Rule {
    fn indentation(self, cx: &LrUnitIndentContext<'_, '_>) -> Option<usize> {
        let after = cx.context().text_after_pos(cx.position(), Assoc::After)?;
        let after = trim_space(&after);
        match self {
            Self::Body | Self::MatchBody | Self::Script => {
                let inner = if matches!(self, Self::Body) && !blank(after) {
                    None
                } else {
                    inner_body(cx)
                };
                let body = inner.or_else(|| (!matches!(self, Self::Script)).then(|| cx.node()));
                body.and_then(|body| indent_body(cx, body, after))
                    .or_else(|| cx.continue_indentation())
            }
            Self::If if starts_with_any(after, &["else:", "elif "]) => cx.base_indent(),
            Self::Loop if starts_with_any(after, &["else:"]) => cx.base_indent(),
            Self::Try if starts_with_any(after, &["except ", "except:", "finally:", "else:"]) => {
                cx.base_indent()
            }
            Self::Match if starts_with_any(after, &["case "]) => deeper(cx),
            Self::Delimited(closer) => {
                let closed = after.first() == Some(&closer);
                let node = cx.node();
                if let Some(open) = node
                    .children()
                    .find(|child| child.range().end > node.range().start)
                {
                    cx.delimited_indent(open, closed)
                } else if closed {
                    cx.base_indent()
                } else {
                    deeper(cx)
                }
            }
            Self::Member => deeper(cx),
            Self::String => None,
            _ => cx.continue_indentation(),
        }
    }
}

fn deeper(cx: &LrUnitIndentContext<'_, '_>) -> Option<usize> {
    Some(cx.base_indent()?.saturating_add(cx.context().unit()))
}

fn inner_body<'a>(cx: &LrUnitIndentContext<'a, '_>) -> Option<SyntaxNode<'a>> {
    let (mut node, mut pos) = (cx.node(), cx.position());
    let context = cx.context();
    let current = context.line_indent(pos, Assoc::Before)?;
    let mut found = None;
    while let Some(before) = node
        .children()
        .rev()
        .find(|child| child.range().start < pos)
    {
        match before.name() {
            "Comment" => pos = before.range().start,
            "Body" | "MatchBody" => {
                if cx.base_indent_for(before)?.saturating_add(context.unit()) <= current {
                    found = Some(before);
                }
                node = before;
            }
            "MatchClause" => node = before,
            _ if before
                .prop(&GROUP)
                .is_some_and(|groups| groups.iter().any(|group| group == "Statement")) =>
            {
                node = before;
            }
            _ => break,
        }
    }
    found
}

fn indent_body(
    cx: &LrUnitIndentContext<'_, '_>,
    body: SyntaxNode<'_>,
    after: &[u16],
) -> Option<usize> {
    let context = cx.context();
    let base = cx.base_indent_for(body)?;
    let current = context.line_indent(cx.position(), Assoc::Before)?;
    let line = context.line_at(cx.position(), Assoc::Before)?;
    let end = cx.node().range().end;
    // Blank or comment-only lines at the dedented end of a suite may belong
    // to an outer scope. A custom separator is significant for this check.
    let state = context.state();
    let text = state.text();
    if current <= base
        && end < line.range.end.saturating_add(100)
        && matches!(
            line.text
                .iter_units(0..line.text.len())
                .ok()?
                .find(|&unit| !is_indent_whitespace(unit)),
            None | Some(0x23)
        )
        && (end <= line.range.end
            || ((text.line_at(end)?.number == line.number
                || state.line_break().iter().copied().all(is_indent_whitespace))
                && text
                    .iter_units(line.range.end..end)
                    .ok()?
                    .all(is_indent_whitespace)))
    {
        return None;
    }
    if current > base
        && (starts_with_any(after, &["else:", "elif ", "except ", "finally:"])
            || case_header(after))
    {
        return None;
    }
    Some(base.saturating_add(context.unit()))
}

fn blank(after: &[u16]) -> bool {
    matches!(after.first(), None | Some(0x23))
}

fn starts_with_any(text: &[u16], prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| {
        text.get(..prefix.len())
            .is_some_and(|start| start.iter().copied().eq(prefix.encode_utf16()))
    })
}

fn case_header(text: &[u16]) -> bool {
    let [0x63, 0x61, 0x73, 0x65, space, value @ ..] = text else {
        return false;
    };
    is_indent_whitespace(*space)
        && value
            .iter()
            .position(|&unit| matches!(unit, 0x3a | 0x3d))
            .is_some_and(|end| end > 0 && value[end] == 0x3a)
}
