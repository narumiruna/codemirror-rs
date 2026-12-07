use super::SyntaxTree;

// FNV-1a over one bit per named row, in tree cursor order.
pub fn packed(tree: &SyntaxTree) -> u32 {
    let mut hash = 2_166_136_261_u32;
    let mut pending = vec![tree.root()];
    while let Some(node) = pending.pop() {
        hash = (hash ^ u32::from(node.is_packed())).wrapping_mul(16_777_619);
        pending.extend(node.children().rev());
    }
    hash
}
