use serde_json::{Value, json};

use crate::{Change, ChangeSet, Text};

use super::super::{
    CssDocument, CssNodeKind, CssPropertySnapshot, css_completion_source_with_properties,
    input::Input,
};

#[test]
fn projected_string_recovery_is_limited_to_one_otherwise_valid_string() {
    fn accepts(original: &str) -> bool {
        let lines = crate::language::line_projection::editor_lines(original).unwrap();
        let mode = super::lr::Mode::Sheet;
        let input = Input::new(lines.as_str(), false);
        let error = super::lr::parse_incremental(&input, mode, None).unwrap_err();
        super::projected_string(original, lines.as_str(), mode, error).is_some()
    }

    let source = ".a { content: \"one\rtwo\"; color: red; }";
    assert!(accepts(source));
    assert!(!accepts(&format!("{source} .b {{ color: ); }}")));
    assert!(!accepts(&format!("{source} {source}")));
    assert!(!accepts(&format!("{}{source}", " ".repeat(64 * 1024))));
}

fn cases() -> impl Iterator<Item = Value> {
    include_str!("empty_value_closer.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn parse(case: &Value) -> CssDocument {
    let text = Text::new(case["input"].as_str().unwrap().replace('§', ""));
    if case["inline"].as_bool().unwrap() {
        CssDocument::parse_styles(text)
    } else {
        CssDocument::parse(text)
    }
}

fn assert_snapshot(doc: &CssDocument, case: &Value) {
    let input = case["input"].as_str().unwrap();
    assert_eq!(doc.text().as_str(), input.replace('§', ""));
    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| {
            let range = node.range();
            let depth = std::iter::successors(node.parent(), |node| node.parent()).count();
            json!([node.kind().name(), range.start, range.end, depth])
        })
        .collect();
    assert_eq!(json!(nodes), case["nodes"], "tree for {input:?}");

    let highlights: Vec<_> = doc
        .highlights(0..doc.text().len())
        .unwrap()
        .map(|span| json!([span.range.start, span.range.end, span.tags[0].name()]))
        .collect();
    assert_eq!(
        json!(highlights),
        case["highlights"],
        "highlights for {input:?}"
    );

    let pos = input.find('§').unwrap();
    let properties = CssPropertySnapshot::from_style_keys(["width", "color"]);
    let completions = [false, true].map(|explicit| {
        css_completion_source_with_properties(doc, pos, explicit, &properties).map(|result| {
            let options: Vec<_> = result
                .options
                .iter()
                .map(|item| json!([item.label, item.kind]))
                .collect();
            json!([result.from, result.to, options])
        })
    });
    assert_eq!(
        json!(completions),
        case["completions"],
        "completion for {input:?}"
    );
}

#[test]
fn terminal_empty_value_closers_match_pinned_css() {
    for case in cases() {
        assert_snapshot(&parse(&case), &case);
    }
}

#[test]
fn terminal_empty_value_closer_edit_matches_pinned_css() {
    let malformed = cases()
        .find(|case| case["input"].as_str().unwrap().contains("--tone: /*😀*/ )"))
        .unwrap();
    let input = malformed["input"].as_str().unwrap();
    let at = input.find(") /*tail*/").unwrap();
    let mut repaired = input.to_owned();
    repaired.remove(at);
    let fixed = cases().find(|case| case["input"] == repaired).unwrap();
    let clean = parse(&fixed);
    let add = ChangeSet::single(Change::new(at..at, ")")).unwrap();
    let broken = clean.reparse(&add).unwrap();
    assert_snapshot(&broken, &malformed);
    let delete = ChangeSet::single(Change::new(at..at + 1, "")).unwrap();
    assert_snapshot(&broken.reparse(&delete).unwrap(), &fixed);
}

#[test]
fn terminal_empty_value_closer_does_not_override_other_recovery() {
    use CssNodeKind::{ArgList, Declaration, Error};

    for damaged in ["color: var( /*😀*/ ", "--tone /*😀*/ "] {
        let source = format!("a {{ {damaged}; width: 2px; }} b {{ color: ] }}");
        let doc = CssDocument::parse(Text::new(&source));
        let at = source.find(']').unwrap();
        let error = doc
            .nodes()
            .find(|node| node.kind() == Error && node.range() == (at..at + 1))
            .unwrap();
        assert_eq!(error.children().len(), 0, "{source}");
        let declarations: Vec<_> = doc
            .nodes()
            .filter(|node| node.kind() == Declaration)
            .map(|node| &source[node.range()])
            .collect();
        assert_eq!(declarations, [damaged, "width: 2px", "color: ]"]);
        if damaged.starts_with("color") {
            assert!(
                doc.nodes().any(|node| {
                    node.kind() == ArgList && &source[node.range()] == "( /*😀*/ "
                })
            );
        }
    }
}
