use codemirror_languages::language::{
    css::{CssDocument, CssTop, parse_raw_utf16 as css},
    lezer::SyntaxTree,
    sass::{SassDialect, SassDocument, SassTop, parse_raw_utf16 as sass},
};
use codemirror_state::Text;
use serde_json::{Value, json};
use std::ops::Range;

fn fingerprint<'a>(rows: impl Iterator<Item = (usize, &'a str, Range<usize>)>) -> Value {
    let mut count = 0;
    let mut hash = 0xcbf29ce484222325u64;
    for (depth, name, range) in rows {
        count += 1;
        for byte in format!("{depth}:{name}:{}:{}\n", range.start, range.end).bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
    }
    json!([count, format!("{hash:x}")])
}

fn raw_rows(tree: &SyntaxTree) -> Value {
    let mut pending = vec![(0, tree.root())];
    fingerprint(std::iter::from_fn(|| {
        let (depth, node) = pending.pop()?;
        pending.extend(node.children().rev().map(|n| (depth + 1, n)));
        Some((depth, node.name(), node.range()))
    }))
}

#[test]
fn stylesheet_nesting_matches_pinned_strict_and_recovering_trees() {
    for row in include_str!("fixtures/stylesheet_nesting.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let depth = row["depth"].as_u64().unwrap() as usize;
        let dialect = row["dialect"].as_str().unwrap();
        let source = match dialect {
            "css" => format!(
                "{}--x: red;{}",
                "a:hover { ".repeat(depth),
                " }".repeat(depth)
            ),
            "sass" => {
                (0..depth)
                    .map(|i| format!("{}.a\n", " ".repeat(i)))
                    .collect::<String>()
                    + &" ".repeat(depth)
                    + "x: 1"
            }
            _ => unreachable!(),
        };
        let units = source.encode_utf16().collect::<Vec<_>>();
        for strict in [true, false] {
            let raw = if dialect == "css" {
                css(CssTop::Sheet, &units, strict)
            } else {
                sass(SassDialect::Indented, SassTop::Sheet, &units, strict)
            }
            .unwrap_or_else(|e| panic!("{dialect} {depth} strict={strict}: {e:?}"));
            assert_eq!(
                raw_rows(&raw),
                row[if strict { "strict" } else { "recovering" }],
                "{dialect} {depth} strict={strict}"
            );
        }
        macro_rules! bytes {
            ($doc:expr,$name:expr) => {{
                let doc = $doc;
                fingerprint(doc.nodes().map(|n| {
                    (
                        std::iter::successors(n.parent(), |p| p.parent()).count(),
                        ($name)(n),
                        n.range(),
                    )
                }))
            }};
        }
        let text = Text::new(source);
        let signature = if dialect == "css" {
            bytes!(
                CssDocument::parse(text),
                |n: codemirror_languages::language::css::CssNode| n.kind().name()
            )
        } else {
            bytes!(
                SassDocument::parse(text, SassDialect::Indented),
                codemirror_languages::language::sass::SassNode::name
            )
        };
        assert_eq!(signature, row["recovering"], "{dialect} {depth} bytes");
    }
}
