use codemirror_rs::language::lezer::{SyntaxNode, SyntaxTree};
use serde_json::{Value, json};

pub fn layout(tree: &SyntaxTree) -> Value {
    let mut pending: Vec<(usize, SyntaxNode<'_>)> = vec![(0, tree.root())];
    let mut depth = 0;
    let mut rows = Vec::new();
    while let Some((level, node)) = pending.pop() {
        assert!(!node.is_error());
        depth = depth.max(level);
        rows.push(json!([
            level,
            node.term(),
            node.name(),
            node.range().start,
            node.range().end
        ]));
        pending.extend(node.children().rev().map(|node| (level + 1, node)));
    }
    let hash = serde_json::to_vec(&rows)
        .unwrap()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
        });
    json!({"maxDepth": depth, "nodes": rows.len(), "hash": format!("{hash:016x}")})
}
