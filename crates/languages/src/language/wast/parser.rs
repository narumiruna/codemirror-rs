use std::{ops::Range, sync::LazyLock};

use super::{
    Node, PublishedTree, WastDocument, WastLinePolicy,
    WastNodeKind::{self, *},
    WastNodeTypes,
    lexer::Lexer,
    tables,
};
use crate::{
    ChangeSet, Text,
    language::{
        lezer::{
            NormalizedEdges, ParseError, Parser, ReuseStats, SyntaxTree, TreeFragment,
            parse_byte_input,
        },
        line_projection::NormalizedInput,
    },
};

pub(in crate::language) static PARSER: LazyLock<Parser> = LazyLock::new(tables::parser);

/// Parse a WAST string without editor line normalization. The tree uses UTF-8
/// byte ranges in `source`. A line comment ends at LF or EOF and includes any CR
/// before that point.
///
/// Both modes apply the LR stack cut. Strict mode projects the exact-unit
/// layout without promoting a scalar interior to a separate byte position.
/// It does not try recovery when parsing stalls. Either mode can return a
/// native parser limit error.
/// Editor services use [`super::WastDocument`].
pub fn parse_raw(source: &str, strict: bool) -> Result<SyntaxTree, ParseError> {
    parse_raw_with_node_types(source, strict, WastNodeTypes::stock())
}

/// Parse raw WAST with exact UTF-16 units. Line breaks are not normalized.
/// Node ranges and error offsets count units. Both modes apply the WAST
/// stack cut. Strict mode does not recover after a stall. There is no local
/// fallback or fragment reuse.
pub fn parse_raw_utf16(source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
    parse_raw_utf16_with_node_types(source, strict, WastNodeTypes::stock())
}

pub(crate) fn parse_raw_utf16_with_node_types(
    source: &[u16],
    strict: bool,
    node_types: WastNodeTypes,
) -> Result<SyntaxTree, ParseError> {
    PARSER
        .raw()
        .parse_wast_units(source, strict)
        .map(|tree| configured_unit_tree(tree, node_types))
}

pub(crate) fn parse_utf16_ranges_with_node_types(
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
    node_types: WastNodeTypes,
) -> Result<SyntaxTree, ParseError> {
    parse_mount(source, ranges, strict, node_types, &[])
}

pub(crate) fn parse_mount(
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
    rows: WastNodeTypes,
    fragments: &[crate::language::BodyFragment<'_>],
) -> Result<SyntaxTree, ParseError> {
    let gaps = crate::language::body_fragments::physical_gaps(
        fragments,
        ranges.first().map_or(0, |r| r.start),
    );
    PARSER
        .raw()
        .parse_mounted_unit_ranges(source, ranges, strict, gaps)
        .map(|tree| configured_unit_tree(tree, rows))
}

pub(crate) fn parse_incremental_utf16_with_node_types(
    source: Vec<u16>,
    strict: bool,
    fragments: &[codemirror_syntax::TreeFragment<'_>],
    node_types: WastNodeTypes,
) -> Result<SyntaxTree, ParseError> {
    PARSER
        .raw()
        .parse_incremental_wast_units(source, strict, fragments)
        .map(|tree| configured_unit_tree(tree, node_types))
}

fn configured_unit_tree(
    tree: codemirror_syntax::SyntaxTree,
    node_types: WastNodeTypes,
) -> SyntaxTree {
    SyntaxTree::from_raw(tree)
        .with_node_types(crate::language_data::NativeLanguage::Wast, node_types.0)
}

pub(crate) fn parse_raw_with_node_types(
    source: &str,
    strict: bool,
    node_types: WastNodeTypes,
) -> Result<SyntaxTree, ParseError> {
    parse_tree(source, &[], strict)
        .map(|tree| tree.with_node_types(crate::language_data::NativeLanguage::Wast, node_types.0))
}

fn parse_tree(
    source: &str,
    fragments: &[TreeFragment<'_>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    if strict {
        parse_byte_input(source, |units| {
            PARSER
                .raw()
                .parse_wast_units(units, true)
                .map(SyntaxTree::from_raw)
        })
    } else {
        PARSER.parse_incremental_wast_recovering(source, fragments)
    }
}

pub(super) fn parse_strict(
    source: &Text,
    reuse: Option<(&WastDocument, &ChangeSet)>,
    policy: WastLinePolicy,
) -> Result<(Vec<Node>, Option<SyntaxTree>), ParseError> {
    let input = policy.input(source);
    let fragments = reuse.map_or_else(Vec::new, |(previous, changes)| {
        fragments(previous, changes, source, &input, true)
    });
    let fragments: Vec<_> = fragments.into_iter().map(Into::into).collect();
    let tree = PARSER
        .raw()
        .parse_incremental_wast_strict(&input.text, &fragments)
        .map(SyntaxTree::from_raw)
        .map_err(|error| error.map_offset(|at| input.original_byte(at)))?;
    let nodes = convert(&tree, |at| input.original_byte(at));
    Ok((nodes, tree.has_incremental_state().then_some(tree)))
}

pub(super) fn parse(
    source: &Text,
    reuse: Option<(&WastDocument, &ChangeSet)>,
    policy: WastLinePolicy,
) -> (Vec<Node>, Option<SyntaxTree>, ReuseStats) {
    parse_published(source, reuse, policy).unwrap_or_else(|| {
        let input = policy.input(source);
        let mut nodes = parse_locally(&input.text);
        for node in &mut nodes {
            node.range = input.original_byte(node.range.start)..input.original_byte(node.range.end);
        }
        (nodes, None, ReuseStats::default())
    })
}

fn parse_published(
    source: &Text,
    reuse: Option<(&WastDocument, &ChangeSet)>,
    policy: WastLinePolicy,
) -> Option<(Vec<Node>, Option<SyntaxTree>, ReuseStats)> {
    let input = policy.input(source);
    let fragments = reuse.map_or_else(Vec::new, |(previous, changes)| {
        fragments(previous, changes, source, &input, false)
    });
    let tree = parse_tree(&input.text, &fragments, false).ok()?;
    let mut stats = tree.reuse_stats();
    stats.resumed_at = input.original_byte(stats.resumed_at);
    let nodes = convert(&tree, |at| input.original_byte(at));
    Some((nodes, tree.has_incremental_state().then_some(tree), stats))
}

fn fragments<'a>(
    previous: &'a WastDocument,
    changes: &ChangeSet,
    source: &Text,
    input: &NormalizedInput<'_>,
    strict: bool,
) -> Vec<TreeFragment<'a>> {
    let tree = match (&previous.published, strict) {
        (Some(PublishedTree::Strict(tree)), true)
        | (Some(PublishedTree::Permissive(tree)), false) => tree,
        _ => return Vec::new(),
    };
    let mut fragments = NormalizedEdges::new(tree, previous.text.len(), changes).fragments(
        source.as_str(),
        input.text.len(),
        |at| input.normalized_byte(at),
    );
    let mut edits = changes.changes().peekable();
    let Some((first, insert)) = edits.next() else {
        return fragments;
    };
    if edits.peek().is_none() {
        return fragments;
    }

    let old_input = previous.line_policy.input(&previous.text);
    let mut old_start = first.end;
    let mut new_start = first.start + insert.len();
    for (edit, insert) in edits {
        let new_end = new_start + (edit.start - old_start);
        let gap = &source.as_str()[new_start..new_end];
        // Leave seam bytes out when an edit can join or split a CRLF.
        let left = usize::from(gap.starts_with('\n'));
        let right = usize::from(gap.ends_with('\r'));
        if gap.len() > left + right {
            fragments.push(TreeFragment {
                tree,
                old_range: old_input.normalized_byte(old_start + left)
                    ..old_input.normalized_byte(edit.start - right),
                new_range: input.normalized_byte(new_start + left)
                    ..input.normalized_byte(new_end - right),
            });
        }
        old_start = edit.end;
        new_start = new_end + insert.len();
    }
    fragments.sort_unstable_by_key(|f| f.new_range.start);
    fragments
}

pub(super) fn convert(tree: &SyntaxTree, original_byte: impl Fn(usize) -> usize) -> Vec<Node> {
    let mut pending = vec![(tree.root(), None::<usize>)];
    let mut nodes: Vec<Node> = Vec::new();
    while let Some((syntax, parent)) = pending.pop() {
        let id = nodes.len();
        let kind = match syntax.name() {
            "Module" => Module,
            "App" => App,
            "(" => OpenParen,
            ")" => CloseParen,
            "Identifier" => Identifier,
            "Type" => Type,
            "Keyword" => Keyword,
            "Number" => Number,
            "String" => String,
            "LineComment" => LineComment,
            "BlockComment" => BlockComment,
            "⚠" => Error,
            _ => unreachable!("unknown WAST node"),
        };
        let range = syntax.range();
        nodes.push(Node::new(
            kind,
            original_byte(range.start)..original_byte(range.end),
            parent,
        ));
        if let Some(parent) = parent {
            nodes[parent].children.push(id);
        }
        pending.extend(syntax.children().rev().map(|child| (child, Some(id))));
    }
    nodes
}

// Keep a complete tree when the LR runtime reaches a work or recovery limit.
fn parse_locally(source: &str) -> Vec<Node> {
    let end = source.len();
    let mut nodes = vec![Node::new(Module, 0..end, None)];
    let mut parent = 0;
    for (kind, range) in Lexer::new(source) {
        match kind {
            OpenParen => {
                parent = push(&mut nodes, parent, App, range.start..end);
                push(&mut nodes, parent, kind, range);
            }
            CloseParen if parent != 0 => {
                nodes[parent].range.end = range.end;
                push(&mut nodes, parent, kind, range);
                parent = nodes[parent].parent.unwrap();
            }
            CloseParen => {
                let error = push(&mut nodes, parent, Error, range.clone());
                push(&mut nodes, error, kind, range);
            }
            Error => {
                // Merge contiguous unrecognized bytes, including ones that
                // immediately follow an unexpected closing token.
                if let Some(last) = last_error(&mut nodes, parent)
                    && last.range.end == range.start
                {
                    last.range.end = range.end;
                } else {
                    push(&mut nodes, parent, Error, range);
                }
            }
            _ => {
                push(&mut nodes, parent, kind, range);
            }
        }
    }
    // Each still-open expression reaches EOF. Omit a missing closing marker
    // when its previous child already records a syntax error.
    while parent != 0 {
        if last_error(&mut nodes, parent).is_none() {
            push(&mut nodes, parent, Error, end..end);
        }
        parent = nodes[parent].parent.unwrap();
    }
    nodes
}

impl Node {
    fn new(kind: WastNodeKind, range: Range<usize>, parent: Option<usize>) -> Self {
        Self {
            kind,
            range,
            parent,
            children: Vec::new(),
        }
    }
}

fn push(nodes: &mut Vec<Node>, parent: usize, kind: WastNodeKind, range: Range<usize>) -> usize {
    let id = nodes.len();
    nodes.push(Node::new(kind, range, Some(parent)));
    nodes[parent].children.push(id);
    id
}

fn last_error(nodes: &mut [Node], parent: usize) -> Option<&mut Node> {
    let &id = nodes[parent].children.last()?;
    let node = &mut nodes[id];
    (node.kind == Error).then_some(node)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranged_tokens_cross_seams_without_reading_excluded_units() {
        use crate::language_data::wast_language;

        // Split the opener, a surrogate pair, and the closer. The gaps
        // contain an earlier closer and an isolated surrogate, neither read.
        let source = [41, 40, 59, 41, 59, 0xd83d, 0xd800, 0xde00, 59, 40, 41, 41];
        let ranges = [1..2, 4..6, 7..9, 10..11];
        let strict = wast_language().configure(Some(true), None);
        let tree = strict.parse_utf16_ranges(&source, &ranges).unwrap();
        let root = tree.root_at(1).unwrap();
        assert_eq!(root.range(), 1..11);
        let comment = root.children().next().unwrap();
        assert_eq!((comment.name(), comment.range()), ("BlockComment", 1..11));
        assert_eq!(root.children().len(), 1);

        let mut broken = source;
        broken[7] = 0xfffd;
        assert!(matches!(
            strict.parse_utf16_ranges(&broken, &ranges),
            Err(ParseError::UnexpectedToken { offset: 4, .. })
        ));
        // EOF is the end of the last selected range, not of the input.
        assert!(matches!(
            strict.parse_utf16_ranges(&source, &[1..2, 10..10]),
            Err(ParseError::InvalidInputRange {
                offset: 10,
                end: 10
            })
        ));
        assert!(matches!(
            strict.parse_utf16_ranges(&source, std::slice::from_ref(&(1..2))),
            Err(ParseError::UnexpectedToken { offset: 2, .. })
        ));
    }

    #[test]
    fn ranged_failed_comment_memo_accepts_openers_split_at_seams() {
        // The selected input is 4096 `(;` pairs without a comment closer.
        // Every opener crosses a gap that contains an excluded `;)`. Close
        // the fallback Apps in batches to isolate tokenizer work from depth.
        let mut source = vec![u16::from(b')')];
        let mut ranges = Vec::new();
        for _ in 0..64 {
            for _ in 0..64 {
                let start = source.len();
                source.extend("(;);".encode_utf16());
                ranges.extend([start..start + 1, start + 3..start + 4]);
            }
            let start = source.len();
            source.push(u16::from(b' '));
            source.extend(std::iter::repeat_n(u16::from(b')'), 64));
            ranges.push(start..source.len());
        }
        let tree =
            parse_utf16_ranges_with_node_types(&source, &ranges, false, WastNodeTypes::stock())
                .unwrap();
        assert_eq!(tree.root().range(), 0..source.len() - 1);
        let nodes = convert(&tree, |pos| pos + 1);
        assert!(!nodes.iter().any(|node| node.kind == BlockComment));
        assert_eq!(
            nodes.iter().filter(|node| node.kind == OpenParen).count(),
            4096
        );
    }

    #[test]
    fn published_tables_handle_complete_and_recovered_input() {
        let complete = "(module ;; 🦀\r\n  (func (result funcref)))";
        let input = NormalizedInput::new(complete);
        assert!(PARSER.parse(&input.text).is_ok());
        let (nodes, _, _) =
            parse_published(&Text::new(complete), None, WastLinePolicy::Default).unwrap();
        assert_eq!(nodes[0].range, 0..complete.len());
        assert!(
            nodes
                .iter()
                .any(|node| { node.kind == Type && &complete[node.range.clone()] == "funcref" })
        );

        let incomplete = ")(module\r\n  (func $f\r\n";
        let input = NormalizedInput::new(incomplete);
        assert!(PARSER.parse(&input.text).is_err());
        let (nodes, _, _) =
            parse_published(&Text::new(incomplete), None, WastLinePolicy::Default).unwrap();
        let end = incomplete.len();
        assert_eq!(nodes[0].range, 0..end);
        assert_eq!(nodes[1].kind, Error);
        assert_eq!(nodes[2].kind, CloseParen);
        assert_eq!(
            nodes.iter().filter(|node| node.range == (end..end)).count(),
            2
        );
    }

    #[test]
    fn published_recovery_closes_deep_open_expressions_at_the_pinned_cut() {
        let source = "(".repeat(4_000);
        let (nodes, tree, reuse) =
            parse_published(&Text::new(&source), None, WastLinePolicy::Default).unwrap();
        assert!(tree.is_some());
        assert_eq!(reuse, ReuseStats::default());
        assert_eq!(nodes[0].range, 0..source.len());
        assert_eq!(nodes.len(), 1 + 3 * source.len());
        let app = nodes
            .iter()
            .find(|node| node.kind == App && node.range.start == 1_999)
            .unwrap();
        assert_eq!(app.range, 1_999..2_800);
        let error = nodes.iter().find(|node| node.kind == Error).unwrap();
        assert_eq!(error.range, 2_800..2_800);

        // Only the first checkpoint is shallow enough to retain. Completing
        // the expression restores that strict prefix, not the recovery cut.
        let repaired = format!("{source}{}", ")".repeat(source.len()));
        let prefix = 0..source.len();
        let tree = tree.unwrap();
        let parsed = PARSER
            .parse_incremental(
                &repaired,
                Some(crate::language::lezer::TreeFragment {
                    tree: &tree,
                    old_range: prefix.clone(),
                    new_range: prefix,
                }),
            )
            .unwrap();
        let reuse = parsed.reuse_stats();
        let nodes = convert(&parsed, std::convert::identity);
        assert_eq!(reuse.resumed_at, 1);
        assert_eq!(reuse.nodes_reused, 1);
        assert_eq!(nodes.len(), 1 + 3 * source.len());
        assert!(nodes.iter().all(|node| node.kind != Error));
    }

    #[test]
    fn raw_checkpoints_keep_only_strict_output_before_recovery() {
        for (depth, cut) in [(2_799, false), (2_800, true)] {
            let source = "(".repeat(depth) + &")".repeat(depth);
            let raw = parse_raw(&source, false).unwrap();
            assert_eq!(raw.reuse_stats(), ReuseStats::default());
            assert_eq!(raw.reused_suffix_actions(), 0);

            let reparse = |tree: &SyntaxTree, new_source: &str, start| {
                PARSER
                    .parse_incremental(
                        new_source,
                        Some(TreeFragment {
                            tree,
                            old_range: 0..source.len(),
                            new_range: start..new_source.len(),
                        }),
                    )
                    .unwrap()
            };
            let shifted = format!(" {source}");
            let reuse = reparse(&raw, &source, 0).reuse_stats();
            let suffix = reparse(&raw, &shifted, 1).reused_suffix_actions();
            if cut {
                assert_eq!((reuse.resumed_at, reuse.nodes_reused), (1, 1));
                assert_eq!(suffix, 0);
            } else {
                let baseline = PARSER.parse_incremental_recovering(&source, &[]).unwrap();
                assert!(reuse.resumed_at > depth);
                assert!(suffix > 0);
                assert_eq!(reuse, reparse(&baseline, &source, 0).reuse_stats());
                assert_eq!(
                    suffix,
                    reparse(&baseline, &shifted, 1).reused_suffix_actions()
                );
            }
        }
    }

    fn deep_app(body: &str) -> std::string::String {
        format!("{}{body}{}", "(".repeat(2_699), ")".repeat(2_699))
    }

    #[test]
    fn synchronous_wrap_shares_the_normalized_app_records() {
        use crate::Change;

        let prefix = "(func)\r;; 🦀\r\n";
        let source = format!("{prefix}{}", deep_app("(i32 \"😀\r\n尾\")"));
        let original = WastDocument::parse(Text::new(&source));
        let opening = "(".repeat(400) + "\r\n";
        let changes = ChangeSet::new(vec![
            Change::new(prefix.len()..prefix.len(), &opening),
            Change::new(source.len()..source.len(), ")".repeat(400)),
        ])
        .unwrap();
        let wrapped = original.reparse(&changes).unwrap();
        assert!(wrapped.nodes().all(|node| node.kind() != Error));
        let (Some(PublishedTree::Permissive(old_tree)), Some(PublishedTree::Permissive(new_tree))) =
            (&original.published, &wrapped.published)
        else {
            panic!("expected two permissive LR trees");
        };
        let old_tree = old_tree.raw();
        let new_tree = new_tree.raw();
        assert_eq!(new_tree.reused_subtrees(), 1);

        let mut old = old_tree.root().children().next_back().unwrap();
        let mut shared = new_tree.root().children().next_back().unwrap();
        assert!(!old.shares_record(shared));
        for _ in 0..400 {
            shared = shared.children().nth(1).unwrap();
        }
        let pin: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/wast_unit_structural_reuse.jsonl"
        ))
        .unwrap();
        for _ in 0..pin["sharedDepth"].as_u64().unwrap() {
            assert!(!old.shares_record(shared));
            old = old.children().nth(1).unwrap();
            shared = shared.children().nth(1).unwrap();
        }
        assert_eq!(old.name(), "App");
        let delta = opening.len() - 1; // CRLF has one parser position.
        let mut pairs = vec![(old, shared)];
        while let Some((old, new)) = pairs.pop() {
            assert!(old.shares_record(new));
            let range = old.range();
            assert_eq!(new.range(), range.start + delta..range.end + delta);
            assert_eq!(old.children().len(), new.children().len());
            pairs.extend(old.children().zip(new.children()));
        }
    }

    fn assert_wast_cut(tree: &SyntaxTree) {
        assert_eq!(tree.raw().reused_subtrees(), 0);
        assert!(
            convert(tree, std::convert::identity)
                .iter()
                .filter(|node| node.kind == Error)
                .count()
                > 1
        );
    }

    #[test]
    fn stale_short_and_foreign_fragments_leave_the_wast_cut_in_place() {
        let source = deep_app("(i32 0)");
        let original = parse_tree(&source, &[], false).unwrap();
        let opening = "(".repeat(400);
        let closing = ")".repeat(400);
        let wrapped = format!("{opening}{source}{closing}");
        let fragment = TreeFragment {
            tree: &original,
            old_range: 0..source.len(),
            new_range: opening.len()..opening.len() + source.len(),
        };
        let hot = parse_tree(&wrapped, std::slice::from_ref(&fragment), false).unwrap();
        assert_eq!(hot.raw().reused_subtrees(), 1);
        assert_wast_cut(&parse_tree(&wrapped, &[], false).unwrap());
        assert_wast_cut(
            &tables::parser()
                .parse_incremental_wast_recovering(&wrapped, std::slice::from_ref(&fragment))
                .unwrap(),
        );
        let stale = wrapped.replace('0', "1");
        assert_wast_cut(&parse_tree(&stale, std::slice::from_ref(&fragment), false).unwrap());

        let mut short = fragment;
        // A short prefix of opening delimiters contains no complete App.
        short.old_range.end = short.old_range.start + 128;
        short.new_range.end = short.new_range.start + 128;
        assert_wast_cut(&parse_tree(&wrapped, &[short], false).unwrap());
    }

    #[test]
    fn real_eof_lookahead_cannot_seed_a_wast_graft() {
        // Each recorded App includes a failed block comment scan that reads
        // through EOF before falling back to '(' and a line comment.
        let source = deep_app("(;; line comment\n i32)");
        let original = parse_tree(&source, &[], false).unwrap();
        assert!(
            convert(&original, std::convert::identity)
                .iter()
                .all(|node| node.kind != Error)
        );
        let wrapped = format!("{}{source}{}", "(".repeat(400), ")".repeat(400));
        assert_wast_cut(
            &parse_tree(
                &wrapped,
                &[TreeFragment {
                    tree: &original,
                    old_range: 0..source.len(),
                    new_range: 400..400 + source.len(),
                }],
                false,
            )
            .unwrap(),
        );
    }

    #[test]
    fn actual_wast_frames_still_reach_the_cut_and_recovery_discards_grafts() {
        let source = deep_app("(i32 0)");
        let original = parse_tree(&source, &[], false).unwrap();
        for (depth, extra_close) in [(2_798, ""), (400, ")")] {
            let wrapped = format!(
                "{}{source}{}{extra_close}",
                "(".repeat(depth),
                ")".repeat(depth)
            );
            assert_wast_cut(
                &parse_tree(
                    &wrapped,
                    &[TreeFragment {
                        tree: &original,
                        old_range: 0..source.len(),
                        new_range: depth..depth + source.len(),
                    }],
                    false,
                )
                .unwrap(),
            );
        }
    }

    #[test]
    fn local_fallback_matches_projected_comment_ranges_for_each_line_policy() {
        let source = ";; 😀\r 0\r\n(module) ;; 猫\r 12";
        let comments = |nodes: Vec<Node>| {
            nodes
                .into_iter()
                .filter(|node| node.kind == LineComment)
                .map(|node| node.range)
                .collect::<Vec<_>>()
        };
        for policy in [
            WastLinePolicy::Default,
            WastLinePolicy::Explicit,
            WastLinePolicy::ExplicitLf,
        ] {
            let text = Text::new(source);
            let input = policy.input(&text);
            let expected = comments(parse_published(&text, None, policy).unwrap().0);
            assert_eq!(expected.len(), 2);
            let actual: Vec<_> = comments(parse_locally(&input.text))
                .into_iter()
                .map(|range| input.original_byte(range.start)..input.original_byte(range.end))
                .collect();
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn local_fallback_finishes_deep_input_without_recursion() {
        // Test the fallback directly. The pinned recovery can now parse
        // this input without reaching the work limit.
        let source = "(".repeat(4_000);
        let nodes = parse_locally(&source);
        assert_eq!(nodes[0].range, 0..source.len());
        assert_eq!(nodes.len(), 1 + 3 * source.len());
        let error = nodes.iter().find(|node| node.kind == Error).unwrap();
        assert_eq!(error.range, source.len()..source.len());
    }
}
