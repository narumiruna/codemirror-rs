pub fn units() -> Vec<u16> {
    let part = "<!--".to_owned() + &"X".repeat(500) + "-->\n";
    ("<root>\n".to_owned() + &part.repeat(18) + "<kid ro></kid>\n</root>")
        .encode_utf16()
        .collect()
}

pub fn signature(tree: &super::SyntaxTree) -> [u32; 2] {
    let mut hash = 2166136261_u32;
    let mut count = 0;
    let mut stack = vec![(0, tree.root())];
    while let Some((depth, node)) = stack.pop() {
        let r = node.range();
        for word in [
            depth,
            usize::from(node.term()),
            r.start,
            r.end,
            usize::from(node.is_packed()),
        ] {
            hash = (hash ^ word as u32).wrapping_mul(16777619);
        }
        count += 1;
        stack.extend(node.children().rev().map(|n| (depth + 1, n)));
    }
    [count, hash]
}
