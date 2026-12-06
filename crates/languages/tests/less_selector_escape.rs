use codemirror_languages::language::less::{LessDocument, less_language, less_syntax_utf16};
use codemirror_state::{Change, ChangeSet, Text, utf16 as unit};
use serde_json::{Value, json};

fn fixture() -> (Value, Vec<String>, [usize; 2]) {
    let row: Value = serde_json::from_str(include_str!("fixtures/less_selector_escape.jsonl"))
        .expect("pinned Less selector escape fixture");
    let lines = serde_json::from_value(row["lines"].clone()).unwrap();
    let edit = serde_json::from_value(row["edit"].clone()).unwrap();
    (row, lines, edit)
}

fn logical_units(source: &str) -> usize {
    source.encode_utf16().count() - source.matches("\r\n").count()
}

fn byte_rows(doc: &LessDocument) -> Value {
    let mut pending = vec![(0, doc.root())];
    let mut rows = Vec::new();
    let unit = |byte| logical_units(&doc.text().as_str()[..byte]);
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push(json!([
            depth,
            node.kind().name(),
            unit(range.start),
            unit(range.end)
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

#[test]
fn byte_document_keeps_one_error_inside_the_escaped_nested_selector() {
    let (row, lines, [from, to]) = fixture();
    for separator in ["\n", "\r\n"] {
        let source = lines.join(separator);
        let escape = "\\31";
        let start = source.find(escape).unwrap();
        let end = start + escape.len();
        assert_eq!(
            [
                logical_units(&source[..start]),
                logical_units(&source[..end])
            ],
            [from, to]
        );
        let before = LessDocument::parse(Text::new(source.as_str()));
        let changes = ChangeSet::single(Change::new(start..end, "")).unwrap();
        let after = before.reparse(&changes).unwrap();
        assert_eq!(byte_rows(&before), row["before"], "separator {separator:?}");
        assert_eq!(byte_rows(&after), row["after"], "separator {separator:?}");
    }
}

#[test]
fn stored_line_document_matches_the_same_pinned_recovery_and_edit() {
    let (row, lines, [from, to]) = fixture();
    let lines = lines
        .iter()
        .map(|line| line.encode_utf16().collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let doc = unit::Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let before = unit::EditorState::new_with_extensions(
        unit::TextInput::Text(&doc),
        unit::EditorSelection::single(0, 0),
        unit::Extension::group([
            unit::StateConfig::default()
                .with_line_separator(&[u16::from(b'|')])
                .into(),
            less_language().utf16_extension(),
        ]),
    )
    .unwrap();
    let changes = unit::ChangeSet::of(
        doc.len(),
        [unit::Change::new(from..to, unit::Text::default())],
    )
    .unwrap();
    let after = unit::TransactionPlan::new(changes)
        .apply(&before)
        .unwrap()
        .state;
    for (state, expected) in [(&before, &row["before"]), (&after, &row["after"])] {
        let syntax = less_syntax_utf16(state).unwrap().unwrap();
        let mut pending = vec![(0, syntax.tree().root())];
        let mut rows = Vec::new();
        while let Some((depth, node)) = pending.pop() {
            let range = node.range();
            rows.push(json!([depth, node.name(), range.start, range.end]));
            pending.extend(node.children().rev().map(|child| (depth + 1, child)));
        }
        assert_eq!(&json!(rows), expected);
    }
}
