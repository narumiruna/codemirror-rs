use codemirror_syntax::{Parser, SyntaxTree, session::RecoveringSession};

fn signature(tree: &SyntaxTree) -> [u32; 2] {
    projected(tree, |n| n)
}

fn projected(tree: &SyntaxTree, at: impl Fn(usize) -> usize) -> [u32; 2] {
    let (mut count, mut hash) = (0, 2166136261_u32);
    let mut stack = vec![(0, tree.root())];
    while let Some((depth, node)) = stack.pop() {
        count += 1;
        let range = node.range();
        for word in [
            depth,
            usize::from(node.term()),
            at(range.start),
            at(range.end),
            usize::from(node.is_packed()),
        ] {
            hash = (hash ^ word as u32).wrapping_mul(16777619);
        }
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    [count, hash]
}

#[test]
fn oversized_buffer_does_not_publish_truncated_token_positions() {
    let parser = Parser::stock_json().with_buffer_length(100_000);
    let text = format!("[\"{}\"]", "x".repeat(70_000));
    let units = text.encode_utf16().collect::<Vec<_>>();
    let tree = parser.parse_dfa_utf16(&units, true).unwrap();
    let array = tree.root().children().next().unwrap();
    let string = array.children().find(|n| n.name() == "String").unwrap();
    assert_eq!(string.range(), 1..units.len() - 1);
    assert!(!string.is_packed());
}

#[test]
fn configured_layout_matches_named_positions_and_packing_at_each_cutoff() {
    let text = format!("[{}]", [r#"{"a":[10,20],"b":"🦀"}"#; 47].join(","));
    let units = text.encode_utf16().collect::<Vec<_>>();
    let mut rows = include_str!("fixtures/configured_buffer_length.tsv")
        .lines()
        .peekable();
    while let Some(row) = rows.peek() {
        let limit = row.split('\t').next().unwrap().parse::<usize>().unwrap();
        let parser = Parser::stock_json();
        assert_eq!(parser.buffer_length(), 1024);
        let original = parser.parse_dfa_utf16(&units, true).unwrap();
        let configured = Box::leak(Box::new(
            parser.with_packed_unit_output().with_buffer_length(limit),
        ));
        assert_eq!(original.belongs_to(configured), limit == 1024);
        assert_eq!(configured.buffer_length(), limit);
        let mut jobs = [true, false]
            .map(|strict| RecoveringSession::new_dfa_units(configured, units.clone(), strict));
        while let Some(row) =
            rows.next_if(|line| line.split('\t').next().unwrap().parse::<usize>().unwrap() == limit)
        {
            let [_, cut, count, hash]: [u32; 4] = row
                .split('\t')
                .map(|v| v.parse::<u32>().unwrap())
                .collect::<Vec<_>>()
                .try_into()
                .unwrap();
            for job in &mut jobs {
                let (out, complete) = job
                    .advance(cut as usize, usize::MAX)
                    .unwrap()
                    .output
                    .unwrap();
                assert_eq!(complete, cut as usize == units.len());
                assert_eq!(signature(&out), [count, hash], "length={limit} cut={cut}");
                if complete {
                    let byte = if limit == 1024 {
                        configured.parse_packed_deterministic(&text)
                    } else {
                        configured.parse(&text)
                    }
                    .unwrap();
                    assert_eq!(
                        projected(&byte, |n| text[..n].encode_utf16().count()),
                        [count, hash],
                        "byte layout, length={limit}"
                    );
                    assert_eq!(
                        signature(&configured.parse_dfa_utf16(&units, true).unwrap()),
                        [count, hash]
                    );
                }
            }
        }
    }
}
