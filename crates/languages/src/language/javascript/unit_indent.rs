// Lossless indentation rules from @codemirror/lang-javascript 6.2.5.
use std::sync::Arc;

use crate::{
    Assoc,
    language::{
        lezer::{LrUnitIndent, LrUnitIndentContext},
        utf16::is_indent_whitespace,
    },
};

pub(super) fn strategy(name: &str, group: Option<&str>) -> Option<LrUnitIndent> {
    Some(match name {
        "IfStatement" => Arc::new(|cx| continued(cx, &[b"else"])),
        "TryStatement" => Arc::new(|cx| continued(cx, &[b"catch", b"finally"])),
        "LabeledStatement" => Arc::new(|cx| cx.base_indent()),
        "SwitchBody" => Arc::new(|cx| {
            let after = after(cx)?;
            let after = trim(&after);
            let units = if after.starts_with(&[u16::from(b'}')]) {
                0
            } else if starts_word(after, b"case") || starts_word(after, b"default") {
                1
            } else {
                2
            };
            add_units(cx, units)
        }),
        "Block" => Arc::new(|cx| {
            let after = after(cx)?;
            let closed = trim(&after).starts_with(&[u16::from(b'}')]);
            cx.delimited_indent(cx.node().children().next()?, closed)
        }),
        "ArrowFunction" => Arc::new(|cx| add_units(cx, 1)),
        "TemplateString" | "BlockComment" => Arc::new(|_| None),
        "JSXElement" => Arc::new(|cx| jsx_line(cx, trim(&after(cx)?).starts_with(&[0x3c, 0x2f]))),
        "JSXEscape" => Arc::new(|cx| jsx_line(cx, after(cx)?.contains(&u16::from(b'}')))),
        "JSXOpenTag" | "JSXSelfClosingTag" => Arc::new(|cx| {
            let col = cx.context().column(cx.node().range().start, Assoc::After)?;
            usize::try_from(col + cx.context().unit() as i128).ok()
        }),
        _ if name == "Property" || group == Some("Statement") => Arc::new(|cx| continued(cx, &[])),
        _ => return None,
    })
}

fn add_units(cx: &LrUnitIndentContext<'_, '_>, units: usize) -> Option<usize> {
    Some(
        cx.base_indent()?
            .saturating_add(units.saturating_mul(cx.context().unit())),
    )
}

fn continued(cx: &LrUnitIndentContext<'_, '_>, except: &[&[u8]]) -> Option<usize> {
    let after = after(cx)?;
    let after = trim(&after);
    let except =
        after.starts_with(&[u16::from(b'{')]) || except.iter().any(|word| starts_word(after, word));
    add_units(cx, usize::from(!except))
}

fn after(cx: &LrUnitIndentContext<'_, '_>) -> Option<Vec<u16>> {
    cx.context().text_after_pos(cx.position(), Assoc::After)
}

fn jsx_line(cx: &LrUnitIndentContext<'_, '_>, closed: bool) -> Option<usize> {
    let context = cx.context();
    Some(
        context
            .line_indent(cx.node().range().start, Assoc::After)?
            .saturating_add(if closed { 0 } else { context.unit() }),
    )
}

fn trim(text: &[u16]) -> &[u16] {
    &text[text
        .iter()
        .take_while(|&&unit| is_indent_whitespace(unit))
        .count()..]
}

fn starts_word(after: &[u16], word: &[u8]) -> bool {
    after
        .get(..word.len())
        .is_some_and(|prefix| equals(prefix, word))
        && after.get(word.len()).is_none_or(|&unit| {
            !u8::try_from(unit).is_ok_and(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
        })
}

fn equals(units: &[u16], word: &[u8]) -> bool {
    units
        .iter()
        .copied()
        .eq(word.iter().copied().map(u16::from))
}

pub(super) fn on_input(prefix: &[u16]) -> bool {
    let prefix = trim(prefix);
    [b"case ".as_slice(), b"default:", b"{", b"}", b"</"]
        .into_iter()
        .any(|word| equals(prefix, word))
}
