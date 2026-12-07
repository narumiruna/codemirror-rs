use std::{ops::Range, sync::LazyLock};

use super::{
    super::lezer::{ParseError, Parser, Specialization, Specializer, SyntaxTree},
    CssNodeKind, Node,
    incremental::{self, Boundary, History},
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

    fn build_parser(top: Mode) -> Parser {
        tables::parser(
            top.top_rule(),
            Specializer::context_free_match(HASH, COLOR, tokens::is_color, tokens::is_color_utf16),
        )
        // Recovery trials query the same action and goto tables at every
        // malformed declaration. Index the shared grammar once per parser.
        .with_compact_transitions()
        // A nested `a:hover` can also begin a declaration. Prune the
        // normal GLR frontier by score to bound repeated ambiguity.
        .with_pruned_recovery()
    }
    pub(super) fn physical_parser(self) -> &'static Parser {
        static SHEET: LazyLock<Parser> =
            LazyLock::new(|| Mode::build_parser(Mode::Sheet).with_predecessor_unit_fragments());
        static STYLES: LazyLock<Parser> =
            LazyLock::new(|| Mode::build_parser(Mode::Styles).with_predecessor_unit_fragments());
        match self {
            Self::Sheet => &SHEET,
            Self::Styles => &STYLES,
        }
    }

    pub(super) fn raw_parser(self) -> &'static Parser {
        static SHEET: LazyLock<Parser> = LazyLock::new(|| Mode::build_parser(Mode::Sheet));
        static STYLES: LazyLock<Parser> = LazyLock::new(|| Mode::build_parser(Mode::Styles));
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

pub(super) fn parse_incremental(
    input: &Input<'_>,
    mode: Mode,
    prefix: Option<(&History, usize)>,
) -> Result<(Vec<Node>, Option<History>), ParseError> {
    let boundary = match mode {
        Mode::Sheet => Boundary::Rule,
        Mode::Styles => Boundary::Declaration,
    };
    incremental::parse(input, mode.raw_parser(), boundary, prefix, |tree| {
        flatten(tree, input)
    })
}

// Recovery parses temporary inputs without reading or collecting checkpoints.
pub(super) fn parse(source: &str) -> Result<Vec<Node>, ParseError> {
    parse_with(Mode::Sheet.raw_parser(), source)
}

pub(super) fn parse_styles(source: &str) -> Result<Vec<Node>, ParseError> {
    parse_with(Mode::Styles.raw_parser(), source)
}

pub(super) fn recover(source: &str, mode: Mode) -> Result<Vec<Node>, ParseError> {
    let input = Input::new(source, false);
    let tree = mode.raw_parser().parse_recovering(&input.text)?;
    Ok(flatten(&tree, &input))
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
