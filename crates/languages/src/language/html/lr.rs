//! Run the published HTML grammar with native element and token contexts.

use std::{ops::Range, sync::LazyLock};

use super::{
    super::lezer::{
        ExternalOptions, ExternalTokenizer, ParseError, Parser, StackView, SyntaxTree, TokenInput,
        Tokenizer, TreeFragment,
    },
    HtmlNodeKind, HtmlOptions, Node, tables,
    tag_context::{self, Token},
};

static RAW_PARSERS: [LazyLock<Parser>; 4] = parsers::<true>();

pub(super) fn parse(
    source: &str,
    options: HtmlOptions,
    fragment: Option<TreeFragment<'_>>,
) -> Option<(Vec<Node>, Option<Box<SyntaxTree>>)> {
    static PARSERS: [LazyLock<Parser>; 4] = parsers::<false>();
    let parser = &PARSERS[parser_index(options)];
    match parser.parse_incremental(source, fragment) {
        Ok(tree) => Some((collect(&tree, source.len()), Some(Box::new(tree)))),
        Err(ParseError::Ambiguous { .. }) => {
            let tree = parser.parse_glr(source).ok()?;
            Some((collect(&tree, source.len()), None))
        }
        Err(_) => None,
    }
}

const fn parsers<const RAW_UNITS: bool>() -> [LazyLock<Parser>; 4] {
    [
        LazyLock::new(|| parser(false, false, RAW_UNITS)),
        LazyLock::new(|| parser(false, true, RAW_UNITS)),
        LazyLock::new(|| parser(true, false, RAW_UNITS)),
        LazyLock::new(|| parser(true, true, RAW_UNITS)),
    ]
}

pub(super) fn raw_parser(options: HtmlOptions) -> &'static Parser {
    &RAW_PARSERS[parser_index(options)]
}

fn parser_index(options: HtmlOptions) -> usize {
    usize::from(options.self_closing_tags) * 2 + usize::from(options.match_closing_tags)
}

/// Parse the stock HTML grammar without nesting or editor services.
/// Input can contain unpaired surrogates. Ranges and error offsets count UTF-16
/// code units. `options` selects the same dialects as the byte parser.
/// Use `strict` to disable error recovery. The Rust LR engine uses bounded
/// recovery, not a full port of Lezer's recovery. Work and stack limits apply
/// in both modes. This function does not use the byte parser's local recovery,
/// mount other parsers, or reuse an earlier tree.
pub fn parse_raw_utf16(
    source: &[u16],
    options: HtmlOptions,
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    RAW_PARSERS[parser_index(options)]
        .raw()
        .parse_lr_utf16(source, strict)
        .map(SyntaxTree::from_raw)
}

pub(super) fn parse_cold_stock_utf16(
    source: &[u16],
    options: HtmlOptions,
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    RAW_PARSERS[parser_index(options)]
        .raw()
        .parse_lr_utf16_retaining_cold_layout(source, strict)
        .map(SyntaxTree::from_raw)
}

/// Parse only the selected parts of the original UTF-16 input with the stock
/// HTML grammar. The ranges must be in bounds, ordered, and nonoverlapping.
/// An empty list or a single empty range selects empty input. If there is
/// more than one range, each range must be nonempty. Tokens and element
/// context see only selected units, including unpaired surrogates. Tree
/// positions count from the first range and retain gaps. Parse errors use
/// absolute input offsets.
/// Dialects, recovery, work limits, and the lack of mounts or reuse are as in
/// [`parse_raw_utf16`].
pub fn parse_raw_utf16_ranges(
    source: &[u16],
    ranges: &[Range<usize>],
    options: HtmlOptions,
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    RAW_PARSERS[parser_index(options)]
        .raw()
        .parse_lr_utf16_ranges(source, ranges, strict)
        .map(SyntaxTree::from_raw)
}

fn collect(tree: &SyntaxTree, len: usize) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    let mut stack = vec![(tree.root(), None::<usize>)];
    while let Some((syntax, parent)) = stack.pop() {
        let id = nodes.len();
        if let Some(parent) = parent {
            nodes[parent].children.push(id);
        }
        nodes.push(Node {
            kind: HtmlNodeKind::from_name(syntax.name()),
            range: syntax.range(),
            parent,
            children: Vec::new(),
        });
        stack.extend(syntax.children().rev().map(|child| (child, Some(id))));
    }
    // Skipped input cannot truncate the root range.
    nodes[0].range.end = len;
    nodes
}

fn parser(self_closing: bool, match_closing: bool, raw_units: bool) -> Parser {
    tag_context::install(
        tables::parser(tokenizers(self_closing, match_closing, raw_units)),
        raw_units,
    )
}

fn tokenizers(self_closing: bool, match_closing: bool, raw_units: bool) -> [Tokenizer; 12] {
    fn external(
        contextual: bool,
        scan: impl Fn(&mut TokenInput<'_>, &StackView<'_>) -> Token + Send + Sync + 'static,
    ) -> Tokenizer {
        // The scans read metered input and immutable tag contexts only.
        Tokenizer::External(ExternalTokenizer::new_deterministic(
            ExternalOptions {
                contextual,
                ..ExternalOptions::default()
            },
            scan,
        ))
    }
    [
        external(false, |input, _| raw(input, b"script", 55, 1)),
        external(false, |input, _| raw(input, b"style", 56, 2)),
        external(false, |input, _| raw(input, b"textarea", 57, 3)),
        external(false, move |input, stack| {
            tag_context::end(input, stack, self_closing)
        }),
        external(true, move |input, stack| {
            tag_context::start(input, stack, match_closing, raw_units)
        }),
        external(false, |input, _| comment(input)),
        0.into(),
        1.into(),
        2.into(),
        3.into(),
        4.into(),
        5.into(),
    ]
}

fn comment(input: &mut TokenInput<'_>) -> Token {
    let start = input.position();
    let mut dashes = 0;
    while let Some(ch) = input.peek(0)? {
        if ch == 45 {
            dashes += 1;
        } else if ch == 62 && dashes >= 2 {
            let token = input.token_at_offset(59, -2)?;
            return Ok((token.end > start).then_some(token));
        } else {
            dashes = 0;
        }
        input.advance(1)?;
    }
    Ok((input.position() > start).then(|| input.token(59)))
}

fn raw(input: &mut TokenInput<'_>, name: &[u8], text: u16, close: u16) -> Token {
    let start = input.position();
    let mut matched = 0;
    let end_state = name.len() + 2;
    while let Some(ch) = input.peek(0)? {
        let expected = match matched {
            0 => b'<',
            1 => b'/',
            end if end == end_state => b'>',
            n => name[n - 2],
        };
        if ch == u16::from(expected) {
            if matched == end_state {
                let back = -(matched as isize);
                let body = input.token_at_offset(text, back)?;
                return Ok(Some(if body.end == start {
                    input.token_at_offset(close, back + 2)?
                } else {
                    body
                }));
            }
            matched += 1;
        } else if matches!(ch, 10 | 13) && input.position() > start {
            let token = input.token_at_offset(text, 1)?;
            // Keep the direct parser's lookahead. Lezer's relative end does
            // not look across the gap after a line break in a ranged parse.
            if !input.is_ranged() {
                input.advance(1)?;
            }
            return Ok(Some(token));
        } else {
            matched = 0;
        }
        input.advance(1)?;
    }
    Ok((input.position() > start).then(|| input.token(text)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use HtmlNodeKind::*;

    fn parse(source: &str, options: HtmlOptions) -> Option<Vec<Node>> {
        super::parse(source, options, None).map(|(nodes, _)| nodes)
    }

    #[test]
    fn uses_published_tables_for_matching_tags_comments_and_raw_bodies() {
        let source = "<!doctype html><main><!--😀---><br/><script>x < 0\r\n&n;</script><style>p{}</style><textarea></textarea></main>";
        let nodes = parse(source, HtmlOptions::default()).expect("strict table parse");
        assert!(
            nodes
                .iter()
                .any(|node| node.kind == Comment && &source[node.range.clone()] == "<!--😀--->")
        );
        assert!(
            nodes.iter().any(
                |node| node.kind == ScriptText && &source[node.range.clone()] == "x < 0\r\n&n;"
            )
        );
        assert!(
            nodes
                .iter()
                .any(|node| node.kind == TextareaText && node.range.is_empty())
        );
        assert!(
            parse(
                "<custom/>",
                HtmlOptions {
                    self_closing_tags: true,
                    ..HtmlOptions::default()
                }
            )
            .is_some()
        );
    }

    fn shape(nodes: &[Node], id: usize) -> String {
        let node = &nodes[id];
        if node.children.is_empty() {
            return node.kind.name().into();
        }
        let children = node
            .children
            .iter()
            .map(|&child| shape(nodes, child))
            .collect::<Vec<_>>()
            .join(",");
        format!("{}({children})", node.kind.name())
    }

    #[test]
    fn strict_element_context_matches_published_dialect_trees() {
        let defaults = HtmlOptions::default();
        let no_match = HtmlOptions {
            match_closing_tags: false,
            ..defaults
        };
        let self_closing = HtmlOptions {
            self_closing_tags: true,
            ..defaults
        };
        for (source, options, expected) in [
            (
                "<a></b>",
                defaults,
                "Document(Element(OpenTag(StartTag,TagName,EndTag),MismatchedCloseTag(StartCloseTag,TagName,EndTag)))",
            ),
            (
                "<ul><li>a<li>b</ul>",
                defaults,
                "Document(Element(OpenTag(StartTag,TagName,EndTag),Element(OpenTag(StartTag,TagName,EndTag),Text),Element(OpenTag(StartTag,TagName,EndTag),Text),CloseTag(StartCloseTag,TagName,EndTag)))",
            ),
            (
                "<svg><path/></svg>",
                defaults,
                "Document(Element(OpenTag(StartTag,TagName,EndTag),Element(SelfClosingTag(StartTag,TagName,SelfClosingEndTag)),CloseTag(StartCloseTag,TagName,EndTag)))",
            ),
            (
                "<div></i><p>bar</p></div>",
                no_match,
                "Document(Element(OpenTag(StartTag,TagName,EndTag),CloseTag(StartCloseTag,TagName,EndTag),Element(OpenTag(StartTag,TagName,EndTag),Text,CloseTag(StartCloseTag,TagName,EndTag)),CloseTag(StartCloseTag,TagName,EndTag)))",
            ),
            (
                "<div></i><",
                no_match,
                "Document(Element(OpenTag(StartTag,TagName,EndTag),CloseTag(StartCloseTag,TagName,EndTag),IncompleteTag))",
            ),
            (
                "<main><p>text<div/></main>",
                self_closing,
                "Document(Element(OpenTag(StartTag,TagName,EndTag),Element(OpenTag(StartTag,TagName,EndTag),Text),Element(SelfClosingTag(StartTag,TagName,SelfClosingEndTag)),CloseTag(StartCloseTag,TagName,EndTag)))",
            ),
        ] {
            let nodes = parse(source, options)
                .unwrap_or_else(|| panic!("{source:?}: expected a strict parse"));
            assert_eq!(shape(&nodes, 0), expected, "{source:?}");
        }
        assert!(parse("<section><span></section>", defaults).is_none());
    }
}
