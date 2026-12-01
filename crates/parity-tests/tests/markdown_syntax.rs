use codemirror_rs::{
    Text,
    language::markdown::{MarkdownDialect, MarkdownDocument},
};

#[test]
fn pinned_markdown_trees() {
    // @codemirror/lang-markdown 6.5.2 and @lezer/markdown 1.8.2.
    // Tree offsets from the UTF-16/LF input are mapped to UTF-8/CRLF.
    let cases: Vec<TreeCase> =
        serde_json::from_str(include_str!("fixtures/markdown_syntax.json")).unwrap();
    check_trees(cases);
}

#[test]
fn pinned_angle_autolink_whitespace() {
    check_trees(pinned_cases(include_str!(
        "fixtures/markdown_angle_autolink_whitespace.jsonl"
    )));
}

#[test]
fn pinned_inline_html_whitespace() {
    check_trees(pinned_cases(include_str!(
        "fixtures/markdown_inline_html_whitespace.jsonl"
    )));
}

#[test]
fn pinned_gfm_autolink_brackets() {
    check_trees(pinned_cases(include_str!(
        "fixtures/markdown_autolink_brackets.jsonl"
    )));
}

#[test]
fn pinned_gfm_table_delimiter_whitespace() {
    check_trees(pinned_cases(include_str!(
        "fixtures/markdown_table_whitespace.jsonl"
    )));
}

#[test]
fn pinned_duplicate_reference_definitions() {
    check_trees(pinned_cases(include_str!(
        "fixtures/markdown_duplicate_references.jsonl"
    )));
}

#[test]
fn pinned_indented_quote_continuations() {
    check_trees(pinned_cases(include_str!(
        "fixtures/markdown_quote_continuation.jsonl"
    )));
}

#[test]
fn pinned_nested_tab_fences() {
    check_trees(pinned_cases(include_str!(
        "fixtures/markdown_nested_tab_fences.jsonl"
    )));
}

#[test]
fn pinned_quote_tab_list_topology() {
    check_trees(pinned_cases(include_str!(
        "fixtures/markdown_quote_tab_lists.jsonl"
    )));
}

#[test]
fn pinned_indented_list_container_ranges() {
    check_trees(pinned_cases(include_str!(
        "fixtures/markdown_list_prefix.jsonl"
    )));
}

#[test]
fn pinned_multiline_quoted_references() {
    check_trees(pinned_cases(include_str!(
        "fixtures/markdown_quoted_references.jsonl"
    )));
}

#[test]
fn pinned_reference_unclosed_destination() {
    check_trees(pinned_cases(include_str!(
        "fixtures/markdown_reference_unclosed_destination.jsonl"
    )));
}

#[test]
fn pinned_reference_lazy_continuation() {
    check_trees(pinned_cases(include_str!(
        "fixtures/markdown_reference_lazy_continuation.jsonl"
    )));
}

fn pinned_cases(fixture: &str) -> impl Iterator<Item = TreeCase> + '_ {
    use serde_json::Value;

    let mut rows = fixture.lines();
    let capture: Value = serde_json::from_str(rows.next().unwrap()).unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    for (category, package) in [
        ("packages", "@codemirror/lang-markdown"),
        ("referenceDependencies", "@lezer/markdown"),
    ] {
        let find = |rows: &Value| {
            rows.as_array()
                .unwrap()
                .iter()
                .find(|row| row["name"] == package)
                .unwrap()
                .clone()
        };
        let actual = find(&capture["packages"]);
        let expected = find(&manifest[category]);
        for key in ["name", "version", "integrity", "commit"] {
            assert_eq!(actual[key], expected[key], "{package}: {key}");
        }
    }
    rows.map(|row| serde_json::from_str(row).unwrap())
}

type TreeCase = (String, String, String, String);

fn check_trees(cases: impl IntoIterator<Item = TreeCase>) {
    for (name, dialect, source, expected) in cases {
        let dialect = match dialect.as_str() {
            "extended" => MarkdownDialect::Extended,
            "commonmark" => MarkdownDialect::CommonMark,
            _ => panic!("unknown Markdown dialect: {dialect}"),
        };
        let doc = MarkdownDocument::parse_with_dialect(Text::new(source), dialect);
        let nodes = doc
            .nodes()
            .map(|node| {
                let range = node.range();
                format!("{}:{}..{}", node.kind().name(), range.start, range.end)
            })
            .collect::<Vec<_>>();
        assert_eq!(nodes.join(" "), expected, "{name}");
    }
}

#[test]
fn keeps_delimiter_depth_bounded_on_large_runs() {
    use codemirror_rs::language::markdown::MarkdownNodeKind;

    let run = "*".repeat(16_000);
    let source = format!("text {run}café{run} end");
    let doc = MarkdownDocument::parse(Text::new(source));
    assert!(
        doc.nodes()
            .any(|node| node.kind() == MarkdownNodeKind::StrongEmphasis)
    );
    assert!(doc.nodes().count() < 1_000);
    assert!(
        doc.nodes()
            .all(|node| doc.text().slice(node.range()).is_some())
    );
}
