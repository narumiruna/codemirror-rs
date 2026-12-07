use std::{ops::Range, sync::LazyLock};

use super::{
    super::{
        css::input::Input,
        lezer::{GrammarSpec, ParseError, Parser, SerializedTables, Specializer, SyntaxTree},
    },
    tables, tokens,
};

pub(in crate::language) static PARSER: LazyLock<Parser> = LazyLock::new(|| {
    Parser::deserialize_with_hooks(
        GrammarSpec {
            tables: SerializedTables {
                version: 14,
                states: tables::STATES,
                state_data: tables::STATE_DATA,
                goto: tables::GOTO,
                token_data: tables::TOKEN_DATA,
            },
            node_names: tables::NODE_NAMES,
            max_term: 173,
            repeat_node_count: tables::REPEAT_NODE_COUNT,
            tokenizers: &tokens::tokenizers(),
            top_rule: tables::TOP_RULE,
            token_prec: 3602,
        },
        &[
            Specializer::context_free(161, tables::IDENTIFIERS),
            Specializer::context_free(55, tables::TAG_NAMES),
        ],
    )
    .expect("valid bundled Jinja parser tables")
});

static NAMES: LazyLock<Vec<&str>> = LazyLock::new(|| tables::NODE_NAMES.split(' ').collect());

#[derive(Debug)]
pub(super) struct Node {
    term: u16,
    pub(super) range: Range<usize>,
    pub(super) parent: Option<usize>,
    pub(super) children: Vec<usize>,
}

impl Node {
    pub(super) fn name(&self) -> &'static str {
        NAMES[usize::from(self.term)]
    }
}

/// Parse the outer Jinja grammar without mounts or editor services.
/// Preserve original UTF-16 units and line endings. Node ranges and strict
/// errors use unit offsets. Permissive mode uses bounded LR recovery.
/// Native parser limits apply in both modes.
pub fn parse_raw_utf16(source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
    PARSER
        .raw()
        .parse_lr_utf16(source, strict)
        .map(SyntaxTree::from_raw)
}

pub(super) fn parse(
    source: &str,
    prefix: Option<(&SyntaxTree, usize)>,
) -> (Vec<Node>, bool, Option<SyntaxTree>) {
    // CodeMirror sends LF to Lezer. Translate normalized byte offsets back.
    let input = Input::new(source, true);
    let fragment = prefix.map(|(tree, end)| input.fragment(tree, end));
    let byte = |at| input.byte(at);
    let input = input.text.as_ref();
    let failure = match PARSER.parse_incremental(input, fragment) {
        Ok(tree) => return (collect(&tree, source.len(), byte), false, Some(tree)),
        Err(ParseError::Ambiguous { .. }) => match PARSER.parse_glr(input) {
            Ok(tree) => return (collect(&tree, source.len(), byte), false, None),
            Err(error) => error,
        },
        Err(error) => error,
    };
    if matches!(failure, ParseError::UnexpectedToken { .. })
        && input.len() <= 64 * 1024
        && let Ok(tree) = PARSER.parse_recovering(input)
    {
        return (collect(&tree, source.len(), byte), true, None);
    }
    let mut nodes = Vec::new();
    push(&mut nodes, 5, 0..source.len(), None);
    push(&mut nodes, 0, 0..source.len(), Some(0));
    (nodes, true, None)
}

fn collect(tree: &SyntaxTree, source_end: usize, byte: impl Fn(usize) -> usize) -> Vec<Node> {
    let mut nodes = Vec::new();
    let mut stack = vec![(tree.root(), None)];
    while let Some((node, parent)) = stack.pop() {
        let range = node.range();
        let id = push(
            &mut nodes,
            node.term(),
            byte(range.start)..byte(range.end),
            parent,
        );
        stack.extend(node.children().rev().map(|child| (child, Some(id))));
    }
    nodes[0].range = 0..source_end;
    nodes
}

fn push(nodes: &mut Vec<Node>, term: u16, range: Range<usize>, parent: Option<usize>) -> usize {
    let id = nodes.len();
    if let Some(parent) = parent {
        nodes[parent].children.push(id);
    }
    nodes.push(Node {
        term,
        range,
        parent,
        children: Vec::new(),
    });
    id
}
