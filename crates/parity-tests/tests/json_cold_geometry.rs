use codemirror_rs::{
    Assoc,
    language::{
        json::{JsonUnitSyntax, json_syntax_utf16},
        lezer::SyntaxTree,
    },
    language_data::json_language,
    utf16::{EditorSelection, EditorState, TextInput, close_brackets::CloseBracketSyntax},
};

fn token(width: usize) -> Vec<u16> {
    format!(
        "\"{}{}\"",
        "é😀".repeat((width - 2) / 3),
        "x".repeat((width - 2) % 3)
    )
    .encode_utf16()
    .collect()
}

fn assert_rows(tree: &SyntaxTree, depth: usize, width: usize, siblings: bool) {
    let prefix = 6 * usize::from(siblings);
    let start = prefix + depth;
    let end = start + width;
    let root = tree.root();
    let len = end + depth + prefix;
    assert_eq!(root.range(), 0..len);

    let mut pending = vec![root];
    let mut leaves = Vec::new();
    while let Some(node) = pending.pop() {
        let range = node.range();
        assert!(
            !range.is_empty(),
            "depth={depth} width={width}, {}: {range:?}",
            node.name()
        );
        assert!(!node.node_type().unwrap().is_error());
        let mut prev = range.start;
        for child in node.children() {
            let span = child.range();
            assert!(
                prev <= span.start && span.end <= range.end,
                "{range:?}: {span:?}"
            );
            prev = span.end;
        }
        if node.children().len() == 0 {
            leaves.push((node.name(), range));
        }
        pending.extend(node.children().rev());
    }
    let expected: Vec<_> = siblings
        .then_some([("[", 0..1), ("True", 1..5), (",", 5..6)])
        .into_iter()
        .flatten()
        .chain((prefix..start).map(|i| ("[", i..i + 1)))
        .chain([("String", start..end)])
        .chain((end..end + depth).map(|i| ("]", i..i + 1)))
        .chain(
            siblings
                .then_some([
                    (",", len - 6..len - 5),
                    ("Null", len - 5..len - 1),
                    ("]", len - 1..len),
                ])
                .into_iter()
                .flatten(),
        )
        .collect();
    assert_eq!(leaves.len(), expected.len());
    for (actual, expected) in leaves.into_iter().zip(expected) {
        assert_eq!(actual, expected, "depth={depth} width={width}");
    }
}

fn assert_lookup(syntax: &JsonUnitSyntax, depth: usize, width: usize, siblings: bool) {
    let prefix = 6 * usize::from(siblings);
    let start = prefix + depth;
    let end = start + width;
    let len = end + depth + prefix;
    let around_wrap = (65_535..=65_537)
        .map(|offset| start + offset)
        .filter(|&position| position < end)
        .map(|position| (position, None));
    for (position, side) in [
        (start, Some(Assoc::After)),
        (start + 3, None), // Between a surrogate pair.
        (start + width / 2, None),
        (end - 1, None),
        (end, Some(Assoc::Before)),
    ]
    .into_iter()
    .chain(around_wrap)
    {
        let leaf = syntax.resolve(position, side).unwrap();
        assert_eq!(syntax.range(leaf), start..end);
        let mut last = leaf;
        while let Some(parent) = syntax.parent(last) {
            let (inner, outer) = (syntax.range(last), syntax.range(parent));
            assert!(outer.start <= inner.start && inner.end <= outer.end);
            last = parent;
        }
        assert_eq!(syntax.range(last), 0..len);
    }
    for (pos, side, span) in [
        (start, Assoc::Before, start - 1..start),
        (end, Assoc::After, end..end + 1),
    ] {
        assert_eq!(syntax.range(syntax.resolve(pos, Some(side)).unwrap()), span);
    }
    let clip = end - 2..end;
    let highlights: Vec<_> = syntax.highlights(clip.clone()).unwrap().collect();
    assert_eq!(highlights.len(), 1);
    assert_eq!(highlights[0].range, clip);
}

#[test]
fn deep_cold_json_keeps_exact_leaf_ranges_and_native_lookup() {
    for strict in [true, false] {
        let language = json_language().configure(Some(strict), Some("JSON geometry"));
        for depth in [2501, 2502, 2503, 2504] {
            for width in [1020, 1024, 1037, 65_535, 65_536, 65_537] {
                for siblings in [false, true] {
                    let mut source = Vec::new();
                    if siblings {
                        source.extend("[true,".encode_utf16());
                    }
                    source.extend(std::iter::repeat_n(u16::from(b'['), depth));
                    source.extend(token(width));
                    source.extend(std::iter::repeat_n(u16::from(b']'), depth));
                    if siblings {
                        source.extend(",null]".encode_utf16());
                    }
                    let state = EditorState::new_with_extensions(
                        TextInput::Units(&source),
                        EditorSelection::single(0, 0),
                        language.utf16_extension(),
                    )
                    .unwrap();
                    let syntax = json_syntax_utf16(&state).unwrap().unwrap();
                    assert_eq!(syntax.language().name(), "JSON geometry");
                    assert_eq!(state.text().to_units(), source);
                    // The attachment may first complete on the structural proof path.
                    // The direct handle also checks the ordinary cold path.
                    let direct = language.parse_utf16(state.text()).unwrap();
                    assert_rows(&direct, depth, width, siblings);
                    assert_rows(syntax.tree(), depth, width, siblings);
                    assert_lookup(&syntax, depth, width, siblings);
                }
            }
        }
    }
}
