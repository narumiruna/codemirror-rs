use serde_json::{Value, json};

use crate::{
    Assoc, Change, ChangeSet, EditorState, Extension, Text, Transaction,
    language_data::{
        NativeLanguage, NativeLanguageSupport, NativeSyntax, StylesheetCompletionSource,
        attached_language_snapshot,
    },
};
use codemirror_state::LINE_SEPARATOR;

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
        super::split_string(original, Some(lines.as_str()), &input, mode, error).is_some()
    }

    let source = ".a { content: \"one\rtwo\"; color: red; }";
    assert!(accepts(source));
    assert!(!accepts(&format!("{source} .b {{ color: ); }}")));
    assert!(!accepts(&format!("{source} {source}")));
    assert!(!accepts(&format!("{}{source}", " ".repeat(64 * 1024))));
}

#[test]
fn stored_string_recovery_is_limited_to_one_otherwise_valid_string() {
    fn accepts(text: Text) -> bool {
        let mode = super::lr::Mode::Sheet;
        let input = Input::for_editor_lines(&text);
        let error = super::lr::parse_incremental(&input, mode, None).unwrap_err();
        super::split_string(text.as_str(), None, &input, mode, error).is_some()
    }

    let first = ".a { content: \"one\\\r";
    let second = "two\"; color: red; }";
    assert!(accepts(Text::from_lines(&[first, second])));
    assert!(!accepts(Text::from_lines(&[
        first,
        &format!("{second} .b {{ color: ); }}"),
    ])));
    assert!(!accepts(Text::from_lines(&[first, second, first, second])));
    assert!(!accepts(Text::from_lines(&[
        &" ".repeat(super::MAX_SPLIT_STRING_BYTES),
        first,
        second,
    ])));
}

#[test]
fn standalone_sheet_and_inline_parsers_keep_raw_string_semantics() {
    let value = "\"one\\\r\ntwo\"";
    let sheet = format!(".a {{ content: {value}; width: 2px; }}");
    let inline = format!("content: {value}; width: 2px;");
    for doc in [
        CssDocument::parse(Text::from_lines(&sheet.split('\n').collect::<Vec<_>>())),
        CssDocument::parse_styles(Text::from_lines(&inline.split('\n').collect::<Vec<_>>())),
    ] {
        assert!(!doc.nodes().any(|node| node.kind() == CssNodeKind::Error));
        let string = doc
            .nodes()
            .find(|node| node.kind() == CssNodeKind::StringLiteral)
            .unwrap();
        assert_eq!(&doc.text().as_str()[string.range()], value);
    }
}

#[test]
fn broken_stored_string_matches_pinned_css_through_repair() {
    fn check(state: &EditorState, snapshot: &Value, name: &str, step: usize) {
        let active = attached_language_snapshot(state).unwrap();
        let NativeSyntax::Css(doc) = active.syntax() else {
            panic!("expected CSS syntax");
        };
        assert_eq!(doc.text(), state.text());
        let nodes: Vec<_> = doc
            .nodes()
            .map(|node| {
                let range = node.range();
                let depth = std::iter::successors(node.parent(), |node| node.parent()).count();
                json!([node.kind().name(), range.start, range.end, depth])
            })
            .collect();
        let at = snapshot["head"].as_u64().unwrap() as usize;
        let sources =
            state.language_data_at::<StylesheetCompletionSource>("autocomplete", at, Assoc::Before);
        let [source] = sources.as_slice() else {
            panic!("expected one CSS completion source");
        };
        let completion = [false, true].map(|explicit| {
            source(state, at, explicit).map(|result| {
                let options: Vec<_> = result
                    .options
                    .iter()
                    .map(|item| json!([item.label, item.kind]))
                    .collect();
                json!([result.from, result.to, options])
            })
        });
        assert_eq!(
            json!(completion),
            snapshot["completion"],
            "{name} step {step}: completion"
        );
        assert_eq!(json!(nodes), snapshot["nodes"], "{name} step {step}: tree");
    }

    static CACHE: std::sync::OnceLock<(Extension, crate::language::lezer::LanguageFacet)> =
        std::sync::OnceLock::new();
    let css = NativeLanguageSupport::for_catalog(NativeLanguage::Css, &CACHE)
        .extension()
        .unwrap();
    for line in include_str!("stored_string.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<_> = row["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        let text = if row["raw"].as_bool().unwrap() {
            Text::new(lines.join("\n"))
        } else {
            Text::from_lines(&lines)
        };
        let separator = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |separator| {
                LINE_SEPARATOR.of(separator.into())
            });
        let extensions = Extension::group([
            css.clone(),
            separator,
            CssPropertySnapshot::from_style_keys(["width", "color"]).extension(),
        ]);
        let mut state = EditorState::create_from_text(text, None, extensions).unwrap();
        let retained = state.clone();
        check(&state, &row["snapshots"][0], name, 0);
        for (i, edit) in row["edits"].as_array().unwrap().iter().enumerate() {
            let from = edit[0].as_u64().unwrap() as usize;
            let to = edit[1].as_u64().unwrap() as usize;
            let insert = Text::from_lines(&[edit[2].as_str().unwrap()]);
            let changes = ChangeSet::single(Change::from_text(from..to, insert)).unwrap();
            state.update(Transaction::new(changes)).unwrap();
            check(&state, &row["snapshots"][i + 1], name, i + 1);
        }
        check(&retained, &row["snapshots"][0], name, 0);
    }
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
