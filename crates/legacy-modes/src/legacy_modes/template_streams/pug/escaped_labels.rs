use std::{ops::Range, sync::LazyLock};

use codemirror_syntax::{ParseError, Parser, SyntaxNode, SyntaxTree};
use regex::Regex;

// The pinned editor grammar does not tokenize JavaScript identifier escapes.
// Retry only at parser errors on an escape, and verify that every substitution
// belongs to a label in the resulting tree. Never change the stream input.

pub(super) struct LabelEdit {
    range: Range<usize>,
    whole_label: bool,
}

fn tree(parser: &Parser, source: &str) -> Result<SyntaxTree, ParseError> {
    match parser.parse(source) {
        Err(ParseError::Ambiguous { .. }) => parser.parse_glr(source),
        result => result,
    }
}

// Find label positions with a grammar pass over equal-length identifier masks.
// Decode only escapes inside those labels in the original source. In particular,
// leave strings, comments and regexp contents untouched. The caller checks every
// substitution against the final tree, including identifier and jump validity.
fn batch(parser: &Parser, source: &str) -> Option<(String, SyntaxTree, Vec<LabelEdit>)> {
    let mut slots = Vec::new();
    let mut mask = source.to_owned();
    for (at, _) in source.match_indices("\\u") {
        if let Some((len, ch)) = decode(&source[at..]) {
            mask.replace_range(at..at + len, &"x".repeat(len));
            slots.push((at..at + len, ch));
        }
    }
    if slots.is_empty() {
        return None;
    }
    let marked = tree(parser, &mask).ok()?;
    let mut nodes = vec![marked.root()];
    let mut out = String::with_capacity(source.len());
    let mut from = 0;
    let mut edits = Vec::new();
    while let Some(node) = nodes.pop() {
        if node.name() == "Label" {
            let label = node.range();
            let start = slots.partition_point(|(r, _)| r.start < label.start);
            for (r, ch) in slots[start..]
                .iter()
                .take_while(|(r, _)| r.end <= label.end)
            {
                out.push_str(&source[from..r.start]);
                let pos = out.len();
                out.push(*ch);
                from = r.end;
                edits.push(LabelEdit {
                    range: pos..out.len(),
                    whole_label: false,
                });
            }
        } else {
            nodes.extend(node.children().rev());
        }
    }
    if edits.is_empty() {
        return None;
    }
    out.push_str(&source[from..]);
    let parsed = tree(parser, &out).ok()?;
    Some((out, parsed, edits))
}

pub(super) fn parse(parser: &Parser, source: &mut String) -> Option<(SyntaxTree, Vec<LabelEdit>)> {
    if source.contains("\\u")
        && let Some((decoded, tree, edits)) = batch(parser, source)
    {
        *source = decoded;
        return Some((tree, edits));
    }
    let mut edits: Vec<LabelEdit> = Vec::new();
    loop {
        let result = tree(parser, source);
        match result {
            Ok(tree) => {
                // Restore the spelling before comparing jump targets. An actual
                // label named `_$L` must not conflict with the private alias.
                for edit in edits.iter().filter(|edit| edit.whole_label) {
                    source.replace_range(edit.range.clone(), "let");
                }
                edits.sort_by_key(|edit| edit.range.start);
                return Some((tree, edits));
            }
            Err(ParseError::UnexpectedToken { offset, .. }) => {
                if let Some((mut len, scalar)) = decode(source.get(offset..)?) {
                    // Each retry must consume a new source occurrence. The only
                    // overlap allowed is aliasing a decoded `let` label below.
                    if edits.last().is_some_and(|edit| edit.range.end > offset) {
                        return None;
                    }
                    // Adjacent escapes in the same name need only one reparse.
                    let mut decoded = String::from(scalar);
                    while let Some((width, ch)) = decode(&source[offset + len..]) {
                        len += width;
                        decoded.push(ch);
                    }
                    source.replace_range(offset..offset + len, &decoded);
                    edits.push(LabelEdit {
                        range: offset..offset + decoded.len(),
                        whole_label: false,
                    });
                } else {
                    let range = let_at_error(source, offset)?;
                    if edits.last().is_some_and(|edit| edit.range.end > range.end) {
                        return None;
                    }
                    source.replace_range(range.clone(), "_$L");
                    edits.push(LabelEdit {
                        range,
                        whole_label: true,
                    });
                }
            }
            Err(_) => return None,
        }
    }
}

// A declaration-looking `let` fails at its colon, and `break let` fails at
// the keyword. Retry only there. The tree must confirm the entire label.
fn let_at_error(source: &str, offset: usize) -> Option<Range<usize>> {
    let tail = source.get(offset..)?;
    if tail.starts_with("let") {
        return Some(offset..offset + 3);
    }
    if !tail.starts_with(':') {
        return None;
    }
    let before = &source[..offset];
    let start = before
        .rmatch_indices("let")
        .find(|&(at, _)| only_trivia(&before[at + 3..]))?
        .0;
    Some(start..start + 3)
}

fn only_trivia(mut text: &str) -> bool {
    loop {
        text = text.trim_start_matches(crate::legacy_modes::js_space);
        if let Some(tail) = text.strip_prefix("/*").and_then(|s| s.split_once("*/")) {
            text = tail.1;
        } else if let Some(tail) = text.strip_prefix("//").and_then(|s| {
            s.find(['\r', '\n', '\u{2028}', '\u{2029}'])
                .map(|at| &s[at..])
        }) {
            text = tail;
        } else {
            return text.is_empty();
        }
    }
}

fn decode(tail: &str) -> Option<(usize, char)> {
    let tail = tail.strip_prefix("\\u")?;
    let (len, hex) = if let Some(braced) = tail.strip_prefix('{') {
        let (hex, _) = braced.split_once('}')?;
        (4 + hex.len(), hex)
    } else {
        (6, tail.get(..4)?)
    };
    if hex.is_empty() || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let scalar = char::from_u32(u32::from_str_radix(hex, 16).ok()?)?;
    Some((len, scalar))
}

pub(super) fn take_label_escapes(
    node: SyntaxNode<'_>,
    source: &str,
    remaining: &mut &[LabelEdit],
) -> Option<()> {
    if remaining.is_empty() || node.name() != "Label" {
        return Some(());
    }
    let range = node.range();
    let len = remaining.partition_point(|edit| edit.range.start < range.end);
    if len == 0 {
        return Some(());
    }
    if remaining[..len].iter().any(|edit| {
        edit.range.start < range.start
            || edit.range.end > range.end
            || edit.whole_label && edit.range != range
    }) {
        return None;
    }
    let label = &source[range];
    if label == "enum" || !identifier(label) {
        return None;
    }
    *remaining = &remaining[len..];
    Some(())
}

pub(super) fn identifier(name: &str) -> bool {
    static IDENTIFIER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\A[$_\p{ID_Start}][$_\p{ID_Continue}\u{200c}\u{200d}]*\z")
            .expect("valid ECMAScript identifier regex")
    });
    IDENTIFIER.is_match(name)
}

#[cfg(test)]
mod tests {
    use super::super::valid_binding;
    #[test]
    fn independent_escapes_do_not_hide_a_later_early_error() {
        let siblings = r"\u0061: {} ".repeat(16);
        let padding = " ".repeat(4096);
        assert!(valid_binding(&format!(
            "= function() {{{padding}{siblings}}}"
        )));
        assert!(!valid_binding(&format!(
            r"= function() {{{siblings}a: \u0061: {{}}}}"
        )));
    }
}
