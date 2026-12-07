fn wrap(depth: usize, inner: &str) -> Vec<u16> {
    format!("{}{inner}{}", "[".repeat(depth), "]".repeat(depth))
        .encode_utf16()
        .collect()
}

fn token(width: usize) -> String {
    format!(
        "\"{}{}\"",
        "é😀".repeat((width - 2) / 3),
        "x".repeat((width - 2) % 3)
    )
}

pub fn input(name: &str) -> Vec<u16> {
    if let Some(params) = name.strip_prefix("array-") {
        let (depth, width) = params.split_once('-').unwrap();
        return wrap(depth.parse().unwrap(), &token(width.parse().unwrap()));
    }
    if let Some(width) = name.strip_prefix("wrap-word-") {
        return wrap(2503, &token(width.parse().unwrap()));
    }
    match name {
        "shallow" => "\r \t{\"name\":\"😀\",\"x\":[0,\"é😀\",null,true,false,{},[]]}  \r"
            .encode_utf16()
            .collect(),
        "lone-surrogate" => vec![91, 34, 0xd800, 34, 93],
        "wide-shallow" => format!("{{\"x\":[{}null]}}    ", "0,\"é😀\",".repeat(15498))
            .encode_utf16()
            .collect(),
        "balanced" => format!(
            "{{\"x\":[{}null]}}",
            ("[0,true,\"x\"],".repeat(250) + &" ".repeat(1040)).repeat(11)
        )
        .encode_utf16()
        .collect(),
        "nested-mixed" => wrap(
            2499,
            &format!(
                "{{\"x\":[1,2,{{\"y\":[{},true,[],4]}}],\"z\":null}}",
                token(1025)
            ),
        ),
        "long-gap-before" => wrap(2503, &format!("{}0", " ".repeat(1100))),
        "long-gap-after" => wrap(2503, &format!("0{}", " ".repeat(1100))),
        "long-gap-outside" => [wrap(2503, &token(1037)), vec![32; 1100]].concat(),
        "rebound-live-eof" => [wrap(2503, &token(1021)), vec![32; 3]].concat(),
        "rebound-checkpoint-eof" => [
            "[0,".encode_utf16().collect(),
            wrap(2503, &token(1021)),
            "]   ".encode_utf16().collect(),
        ]
        .concat(),
        "invalid-layout" | "shifted-gap" => {
            let gap = " ".repeat(1100);
            let input = wrap(2502, &format!("[[0{gap}]{gap}]"));
            if name == "shifted-gap" {
                // Shift the first lookahead payload from 3605 to 65536.
                [vec![32; 65_536 - 3605], input].concat()
            } else {
                input
            }
        }
        "missing" => "[0,]".encode_utf16().collect(),
        "astral-error" => "[0,😀1,2]".encode_utf16().collect(),
        "unterminated" => wrap(2503, "\"not closed"),
        "over-depth" => wrap(2801, "0"),
        _ => panic!("unknown case: {name}"),
    }
}

/// A measured pinned layout must not be used as native syntax in these cases.
pub fn needs_native(name: &str) -> bool {
    matches!(
        name,
        "invalid-layout" | "long-gap-after" | "shifted-gap" | "wrap-word-65536" | "wrap-word-65537"
    )
}

pub fn rows() -> impl Iterator<Item = Vec<&'static str>> {
    include_str!("cold_json.tsv")
        .lines()
        .map(|line| line.split('\t').collect())
}

pub fn named(root: super::SyntaxNode<'_>, mut emit: impl FnMut(&[usize])) {
    let mut pending = vec![(root, 0)];
    while let Some((node, depth)) = pending.pop() {
        let span = node.range();
        emit(&[
            depth,
            usize::from(node.term()),
            span.start,
            span.end,
            node.children().len(),
        ]);
        pending.extend(node.children().rev().map(|node| (node, depth + 1)));
    }
}

pub fn hash(hash: &mut u32, words: impl IntoIterator<Item = usize>) {
    for word in words {
        *hash = (*hash ^ word as u32).wrapping_mul(16_777_619);
    }
}
