use std::{
    collections::HashSet,
    fmt,
    ops::Range,
    sync::{Arc, LazyLock},
};

use super::{
    super::lezer::{ParseError, Parser, ReuseStats, Specialization, Specializer, SyntaxTree},
    CssNodeKind, Node,
    input::Input,
    tables, tokens,
};

const HASH: u16 = 172;
const COLOR: Specialization = Specialization::Replace(152);

/// The top rule for a raw CSS parse.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Mode {
    /// Parse a complete stylesheet (`StyleSheet`).
    #[default]
    Sheet,
    /// Parse a declaration list (`Styles`).
    Styles,
}

impl Mode {
    fn top_rule(self) -> [u16; 2] {
        match self {
            Self::Sheet => [0, 6],
            Self::Styles => [1, 129],
        }
    }

    /// The top rule's term ID in the pinned grammar.
    pub fn term(self) -> u16 {
        self.top_rule()[1]
    }

    fn parser(self, color: Specializer) -> Parser {
        tables::parser(self.top_rule(), color, false)
    }

    pub(super) fn raw_parser(self) -> &'static Parser {
        fn build(top: Mode) -> Parser {
            tables::parser(
                top.top_rule(),
                Specializer::context_free_match(
                    HASH,
                    COLOR,
                    tokens::is_color,
                    tokens::is_color_utf16,
                ),
                true,
            )
            // A nested `a:hover` can also begin a declaration. Prune the
            // normal GLR frontier by score to bound repeated ambiguity.
            .with_pruned_recovery()
        }
        static SHEET: LazyLock<Parser> = LazyLock::new(|| build(Mode::Sheet));
        static STYLES: LazyLock<Parser> = LazyLock::new(|| build(Mode::Styles));
        match self {
            Self::Sheet => &SHEET,
            Self::Styles => &STYLES,
        }
    }

    fn no_colors(self) -> &'static Parser {
        static SHEET: LazyLock<Parser> =
            LazyLock::new(|| Mode::Sheet.parser(Specializer::context_free(HASH, &[])));
        static STYLES: LazyLock<Parser> =
            LazyLock::new(|| Mode::Styles.parser(Specializer::context_free(HASH, &[])));
        match self {
            Self::Sheet => &SHEET,
            Self::Styles => &STYLES,
        }
    }

    fn fragment_parser(self) -> &'static Parser {
        static SHEET: LazyLock<Parser> = LazyLock::new(|| Mode::Sheet.parser(color_callback()));
        static STYLES: LazyLock<Parser> = LazyLock::new(|| Mode::Styles.parser(color_callback()));
        match self {
            Self::Sheet => &SHEET,
            Self::Styles => &STYLES,
        }
    }
}

/// Parse exact UTF-16 units. Ranges and error offsets count units, including
/// unpaired surrogates, and line breaks are not normalized. This bare tree has
/// no configured node properties. Strict parsing skips recovery. Permissive
/// parsing uses bounded grammar recovery, not the byte document's fallback.
/// The native runtime can reach a limit or recover differently from Lezer.
pub fn parse_raw_utf16(top: Mode, source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
    top.raw_parser()
        .raw()
        .parse_lr_utf16(source, strict)
        .map(SyntaxTree::from_raw)
}

/// Parse ordered, nonoverlapping, in-bounds parts of the original UTF-16 input.
/// An empty list or a single empty range selects empty input. If there is more
/// than one range, each range must be nonempty. Tokens and specializers read
/// only selected units. Tree positions count from the first range and retain
/// gaps. Parse errors use absolute input offsets. See [`parse_raw_utf16`] for
/// the recovery policy and tree properties.
pub fn parse_raw_utf16_ranges(
    top: Mode,
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    top.raw_parser()
        .raw()
        .parse_lr_utf16_ranges(source, ranges, strict)
        .map(SyntaxTree::from_raw)
}

#[derive(Debug)]
pub(super) struct Strict {
    tree: SyntaxTree,
    colors: Option<Arc<ColorParser>>,
}

impl Strict {
    pub(super) fn reuse_stats(&self) -> ReuseStats {
        self.tree.reuse_stats()
    }
}

struct ColorParser {
    parser: Parser,
    spellings: HashSet<Box<str>>,
}

impl fmt::Debug for ColorParser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ColorParser")
            .field("spellings", &self.spellings.len())
            .finish_non_exhaustive()
    }
}

pub(super) fn parse_incremental(
    input: &Input<'_>,
    mode: Mode,
    prefix: Option<(&Strict, usize)>,
) -> Result<(Vec<Node>, Option<Strict>), ParseError> {
    // The color callback only replaces exact hex spellings of these lengths.
    // Include all potential matches; an entry cannot affect a longer hash token.
    let logical = input.text.as_ref();
    let spellings: HashSet<_> = logical
        .match_indices('#')
        .flat_map(|(at, _)| {
            tokens::COLOR_LENGTHS.into_iter().filter_map(move |len| {
                logical
                    .get(at..at + len)
                    .filter(|text| tokens::is_color(text))
            })
        })
        .collect();
    // Keep the parser identity only if its immutable table covers the new
    // input. A new spelling needs a new parser and a fresh checkpoint history.
    let colors = if let Some(old) = prefix.and_then(|(strict, _)| strict.colors.as_ref())
        && spellings.iter().all(|&text| old.spellings.contains(text))
    {
        Some(Arc::clone(old))
    } else if spellings.is_empty() {
        None
    } else {
        let entries: Vec<_> = spellings.iter().map(|&text| (text, COLOR)).collect();
        Some(Arc::new(ColorParser {
            parser: mode.parser(Specializer::context_free(HASH, &entries)),
            spellings: spellings.into_iter().map(Into::into).collect(),
        }))
    };
    let parser = colors
        .as_ref()
        .map_or_else(|| mode.no_colors(), |colors| &colors.parser);
    let fragment = prefix.map(|(strict, end)| input.fragment(&strict.tree, end));
    match parser.parse_incremental(&input.text, fragment) {
        Ok(tree) => Ok((flatten(&tree, input), Some(Strict { tree, colors }))),
        Err(ParseError::Ambiguous { .. }) => parser
            .parse_glr(&input.text)
            .map(|tree| (flatten(&tree, input), None)),
        Err(error) => Err(error),
    }
    .map_err(|error| error.map_offset(|at| input.byte(at)))
}

// Recovery parses temporary inputs without reading or collecting checkpoints.
pub(super) fn parse(source: &str) -> Result<Vec<Node>, ParseError> {
    parse_with(Mode::Sheet.fragment_parser(), source)
}

pub(super) fn parse_styles(source: &str) -> Result<Vec<Node>, ParseError> {
    parse_with(Mode::Styles.fragment_parser(), source)
}

pub(super) fn recover(source: &str, mode: Mode) -> Result<Vec<Node>, ParseError> {
    recover_input(&Input::new(source, false), mode)
}

pub(super) fn recover_input(input: &Input<'_>, mode: Mode) -> Result<Vec<Node>, ParseError> {
    let tree = mode.fragment_parser().parse_recovering(&input.text)?;
    Ok(flatten(&tree, input))
}

pub(super) fn accepts_strict(source: &str, mode: Mode) -> bool {
    accepts_strict_logical(&Input::new(source, false).text, mode)
}

pub(super) fn accepts_strict_logical(logical: &str, mode: Mode) -> bool {
    parse_strict(mode.fragment_parser(), logical).is_ok()
}

fn color_callback() -> Specializer {
    Specializer::new(HASH, |text, _| Ok(tokens::is_color(text).then_some(COLOR)))
}

fn parse_with(parser: &Parser, source: &str) -> Result<Vec<Node>, ParseError> {
    let input = Input::new(source, false);
    let tree = parse_strict(parser, &input.text)?;
    Ok(flatten(&tree, &input))
}

fn parse_strict(parser: &Parser, text: &str) -> Result<SyntaxTree, ParseError> {
    parser.parse(text).or_else(|error| match error {
        ParseError::Ambiguous { .. } => parser.parse_glr(text),
        other => Err(other),
    })
}

fn flatten(tree: &SyntaxTree, input: &Input<'_>) -> Vec<Node> {
    let mut stack = vec![(tree.root(), None::<usize>)];
    let mut nodes: Vec<Node> = Vec::new();
    while let Some((syntax, parent)) = stack.pop() {
        let id = nodes.len();
        let range = syntax.range();
        if let Some(parent) = parent {
            nodes[parent].children.push(id);
        }
        nodes.push(Node {
            kind: CssNodeKind::from_name(syntax.name()),
            term: Some(syntax.term()),
            range: input.byte(range.start)..input.byte(range.end),
            parent,
            children: Vec::new(),
        });
        stack.extend(syntax.children().rev().map(|child| (child, Some(id))));
    }
    nodes
}

#[cfg(test)]
mod tests {
    #[test]
    fn published_tables_use_local_comment_and_external_color_hooks() {
        use super::CssNodeKind::*;
        let source = "/*x\r\n😀*/\r\n@media (width >= 12px) {} @charset \"UTF-8\";";
        let nodes = super::parse(source).unwrap();
        let tagged: Vec<_> = nodes
            .iter()
            .filter(|node| {
                matches!(
                    node.kind,
                    Comment | Media | FeatureName | Unit | CompareOp | Charset
                )
            })
            .map(|node| (node.kind, &source[node.range.clone()]))
            .collect();
        assert_eq!(
            tagged,
            [
                (Comment, "/*x\r\n😀*/"),
                (Media, "@media"),
                (FeatureName, "width"),
                (CompareOp, ">="),
                (Unit, "px"),
                (Charset, "@charset"),
            ]
        );
        let source = "a { --color: #ffe; }";
        let nodes = super::parse(source).unwrap();
        assert!(
            nodes
                .iter()
                .any(|node| node.kind == ColorLiteral && &source[node.range.clone()] == "#ffe")
        );
    }
}
