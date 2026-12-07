use codemirror_languages::language::{
    css::{CssDocument, CssNode},
    less::{LessDocument, LessNode},
    sass::{SassDialect, SassDocument, SassNode},
};
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

#[test]
fn recovery_matches_pinned_item_and_size_boundaries() {
    for row in include_str!("fixtures/stylesheet_recovery_boundaries.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let dialect = row["dialect"].as_str().unwrap();
        let source = format!(
            "{}{}{}",
            row["head"].as_str().unwrap(),
            " ".repeat(row["count"].as_u64().unwrap() as usize),
            row["tail"].as_str().unwrap()
        );
        macro_rules! replay {
            ($parse:expr, $doc:ty, $name:expr) => {{
                let parse = $parse;
                let tree = |doc: &$doc| {
                    json!(
                        doc.nodes()
                            .map(|node| {
                                let depth =
                                    std::iter::successors(node.parent(), |p| p.parent()).count();
                                let r = node.range();
                                json!([($name)(node), r.start, r.end, depth])
                            })
                            .collect::<Vec<_>>()
                    )
                };
                let old = parse(Text::new(&source));
                assert_eq!(
                    tree(&old),
                    row["before"],
                    "{dialect} {} bytes",
                    source.len()
                );
                let forks = row["forks"].as_array().unwrap();
                let edge = forks
                    .iter()
                    .find(|f| f["probe"] == "edge")
                    .map(|f| f["at"].as_u64().unwrap() as usize);
                for (index, fork) in forks.iter().enumerate() {
                    let at = fork["at"].as_u64().unwrap() as usize;
                    let del = fork["del"].as_u64().unwrap() as usize;
                    let changes = ChangeSet::single(Change::new(
                        at..at + del,
                        fork["insert"].as_str().unwrap(),
                    ))
                    .unwrap();
                    let edited = old.reparse(&changes).unwrap();
                    assert_eq!(tree(&edited), fork["after"], "{dialect} fork {index}");
                    assert_eq!(
                        tree(&parse(edited.text().clone())),
                        fork["after"],
                        "{dialect} cold {index}"
                    );
                    let resume = edited.recovery_resume();
                    if let Some(edge) = edge {
                        // The byte DFA reads the unit after the delimiter. The Sass
                        // newline hook ends at the frontier and need not read .keep.
                        let warm = match fork["probe"].as_str().unwrap() {
                            "tail" | "after" => true,
                            "inside" => false,
                            "edge" => dialect == "sass",
                            other => panic!("unknown edit probe {other}"),
                        };
                        if warm {
                            let logical_edge = edge - source[..edge].matches("\r\n").count();
                            assert_eq!(resume, Some(logical_edge), "{dialect} fork {index}");
                            assert!(
                                old.nodes()
                                    .any(|n| ($name)(n) == "⚠" && n.range().end < edge)
                            );
                        } else {
                            assert_eq!(resume, None, "{dialect} changed observed input");
                        }
                    }
                    assert_eq!(tree(&old), row["before"], "retained {dialect}");
                }
            }};
        }
        match dialect {
            "css" | "styles" => replay!(
                if dialect == "styles" {
                    CssDocument::parse_styles
                } else {
                    CssDocument::parse
                },
                CssDocument,
                |n: CssNode| n.kind().name()
            ),
            "less" => replay!(LessDocument::parse, LessDocument, |n: LessNode| n
                .kind()
                .name()),
            "sass" | "scss" => replay!(
                |text| SassDocument::parse(
                    text,
                    if dialect == "sass" {
                        SassDialect::Indented
                    } else {
                        SassDialect::Scss
                    }
                ),
                SassDocument,
                SassNode::name
            ),
            _ => unreachable!(),
        }
    }
}
