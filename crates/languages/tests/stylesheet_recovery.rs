use codemirror_autocomplete::autocomplete::session::SourceResult;
use codemirror_languages::language::{
    IndentOptions, StreamSettings,
    css::{CssDocument, CssPropertySnapshot, css_completion_source_with_properties},
    less::{LessDocument, less_completion_source_with_properties},
    sass::{SassDialect, SassDocument, sass_completion_source_with_properties},
};
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn signature(result: Option<SourceResult>) -> Value {
    json!(result.map(|r| {
        let mut hash = 2166136261u32;
        for item in r.options.iter() {
            for byte in item
                .label
                .bytes()
                .chain([0])
                .chain(item.kind.as_deref().unwrap().bytes())
                .chain([0])
                .chain(item.insert.as_deref().unwrap_or_default().bytes())
                .chain(std::iter::once(b'\n'))
            {
                hash = (hash ^ u32::from(byte)).wrapping_mul(16777619);
            }
        }
        (r.from, r.to, r.options.len(), hash)
    }))
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn stylesheet_edits_match_pinned_trees_and_services() {
    let properties = CssPropertySnapshot::from_style_keys(["height", "width"]);
    for line in include_str!("fixtures/stylesheet_recovery.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let dialect = row["dialect"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let intact = row["intact"].as_str().unwrap();
        let broken = row["broken"].as_str().unwrap();
        let at = byte(&row["at"]);
        let mut draft = source.to_owned();
        draft.replace_range(at..at + intact.len(), broken);
        let change = |del: &str, insert: &str| {
            ChangeSet::single(Change::new(at..at + del.len(), insert)).unwrap()
        };
        macro_rules! replay {
            ($parse:expr, $name:expr, $complete:ident) => {{
                let parse = $parse;
                let initial = parse(Text::new(source));
                let edited = initial.reparse(&change(intact, broken)).unwrap();
                let restored = edited.reparse(&change(broken, intact)).unwrap();
                for (doc, expected) in [
                    (&initial, &row["before"]),
                    (&edited, &row["draft"]),
                    (&parse(Text::new(&draft)), &row["draft"]),
                    (&restored, &row["before"]),
                ] {
                    let label = format!("{dialect}: {:?}", doc.text().as_str());
                    let nodes = doc
                        .nodes()
                        .map(|node| {
                            let depth =
                                std::iter::successors(node.parent(), |p| p.parent()).count();
                            let range = node.range();
                            json!([($name)(node), range.start, range.end, depth])
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(json!(nodes), expected["nodes"], "tree {label}");
                    for line in expected["lines"].as_array().unwrap() {
                        let (from, to) = (byte(&line[0]), byte(&line[1]));
                        let indent = doc.indentation(
                            from,
                            StreamSettings::default(),
                            IndentOptions::default(),
                        );
                        let fold = doc.foldable(from, to).map(|r| [r.start, r.end]);
                        assert_eq!(json!([from, to, indent, fold]), *line, "line {label}");
                    }
                    for probe in expected["probes"].as_array().unwrap() {
                        let at = byte(&probe[0]);
                        for (idx, explicit) in [false, true].into_iter().enumerate() {
                            assert_eq!(
                                signature($complete(doc, at, explicit, &properties)),
                                probe[idx + 1],
                                "completion {at} {label}"
                            );
                        }
                    }
                }
            }};
        }
        use codemirror_languages::language::{css::CssNode, less::LessNode, sass::SassNode};
        match dialect {
            "css" | "styles" => replay!(
                if dialect == "styles" {
                    CssDocument::parse_styles
                } else {
                    CssDocument::parse
                },
                |n: CssNode| n.kind().name(),
                css_completion_source_with_properties
            ),
            "less" => replay!(
                LessDocument::parse,
                |n: LessNode| n.kind().name(),
                less_completion_source_with_properties
            ),
            "sass" | "scss" => replay!(
                |text| SassDocument::parse(
                    text,
                    if dialect == "scss" {
                        SassDialect::Scss
                    } else {
                        SassDialect::Indented
                    }
                ),
                SassNode::name,
                sass_completion_source_with_properties
            ),
            _ => unreachable!(),
        }
    }
}
