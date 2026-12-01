use codemirror_rs::{
    EditorState, Extension, Text, Transaction,
    language::{
        BidiIsolateOptions, HighlightTag, IndentOptions, fold::foldable_in_state, get_indentation,
        java::JavaTop, lezer::style_tags,
    },
    language_data::{NativeSyntax, attached_language_snapshot, java_language, rust_language},
    view::Viewport,
};
use serde_json::{Value, json};

fn check(state: &EditorState, expected: &Value, case: &str) {
    let snapshot = attached_language_snapshot(state).unwrap();
    let options = BidiIsolateOptions {
        always_isolate: true,
        ..Default::default()
    };
    let viewport = Viewport::complete(state.text());
    let (nodes, syntax_lines, marks) = match snapshot.syntax() {
        NativeSyntax::Rust(doc) => (
            doc.nodes()
                .map(|node| {
                    let depth =
                        std::iter::successors(node.parent(), |parent| parent.parent()).count();
                    let ty = node.node_type().unwrap();
                    let range = node.range();
                    json!([depth, ty.term(), ty.name(), range.start, range.end])
                })
                .collect::<Vec<_>>(),
            doc.syntax_lines(),
            doc.bidi_isolate_marks(&viewport, options).unwrap(),
        ),
        NativeSyntax::Java(doc) => (
            doc.nodes()
                .map(|node| {
                    let depth =
                        std::iter::successors(node.parent(), |parent| parent.parent()).count();
                    let range = node.range();
                    json!([depth, node.term(), node.name(), range.start, range.end])
                })
                .collect(),
            doc.syntax_lines(),
            doc.bidi_isolate_marks(&viewport, options).unwrap(),
        ),
        _ => unreachable!(),
    };
    assert_eq!(state.text().as_str(), expected["text"], "{case} text");
    assert_eq!(json!(nodes), expected["nodes"], "{case} tree");
    let lines: Vec<_> = (1..=syntax_lines.line_count())
        .map(|n| {
            let line = syntax_lines.line(n).unwrap();
            let from = line.range.start;
            let to = line.range.end;
            let indent = get_indentation(state, from, IndentOptions::default(), None).unwrap();
            let fold = foldable_in_state(state, from, to).map(|range| [range.start, range.end]);
            let cr_end_indent = line
                .text
                .ends_with('\r')
                .then(|| get_indentation(state, to, IndentOptions::default(), None).unwrap())
                .flatten();
            json!([from, to, line.text, indent, fold, cr_end_indent])
        })
        .collect();
    assert_eq!(json!(lines), expected["lines"], "{case} lines and services");
    let ranges: Vec<_> = marks
        .iter(0)
        .map(|mark| {
            assert_eq!(mark.value.bidi_direction(), None);
            [mark.from, mark.to]
        })
        .collect();
    assert_eq!(json!(ranges), expected["marks"], "{case} isolate ranges");
    let (from, to): (usize, usize) = expected["paint"]
        .as_array()
        .unwrap()
        .first()
        .map_or((0, state.text().len()), |span| {
            serde_json::from_value(span.clone()).unwrap()
        });
    let paint: Vec<_> = snapshot
        .highlights(from..to)
        .unwrap()
        .into_iter()
        .filter(|span| span.tags.iter().any(|tag| tag.name() == "docComment"))
        .map(|span| [span.range.start, span.range.end])
        .collect();
    assert_eq!(json!(paint), expected["paint"], "{case} configured paint");
}

fn comment_props() -> codemirror_rs::language::lezer::NodePropSource {
    style_tags([("LineComment", vec![HighlightTag::new("docComment")])]).unwrap()
}

fn cases(top: &str, language: impl Fn(bool) -> Extension) {
    let row = include_str!("fixtures/rust_java_explicit_text_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["top"] == top);
    let mut tested = 0;
    for row in row {
        for strict in [false, true] {
            if strict && row["broken"] == true {
                continue;
            }
            let mut state = if let Some(source) = row["doc"].as_str() {
                EditorState::with_line_separator(source, "||", language(strict)).unwrap()
            } else {
                let lines: Vec<_> = row["doc"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|line| line.as_str().unwrap())
                    .collect();
                EditorState::create_from_text(Text::from_lines(&lines), None, language(strict))
                    .unwrap()
            };
            assert!(state.text().has_explicit_lines());
            let case = format!("{} strict={strict}", row["name"]);
            check(&state, &row["before"], &format!("{case} before edit"));
            let retained = state.clone();
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(row["edit"].clone()).unwrap();
            let changes = state.changes([(from..to, insert)]).unwrap();
            state.update(Transaction::new(changes)).unwrap();
            check(&state, &row["after"], &format!("{case} after edit"));
            check(&retained, &row["before"], &format!("{case} retained"));
            tested += 1;
        }
    }
    assert!(tested > 0);
}

#[test]
fn rust_synchronous_attachment_uses_stored_lines() {
    cases("SourceFile", |strict| {
        rust_language()
            .configure(Some(strict), None)
            .with_node_props(&[comment_props()])
            .extension()
    });
}

#[test]
fn java_program_synchronous_attachment_uses_stored_lines() {
    cases("Program", |strict| {
        java_language()
            .configure(Some(JavaTop::Program), Some(strict), None)
            .with_node_props(&[comment_props()])
            .extension()
    });
}

#[test]
fn java_class_content_synchronous_attachment_uses_stored_lines() {
    cases("ClassContent", |strict| {
        java_language()
            .configure(Some(JavaTop::ClassContent), Some(strict), None)
            .with_node_props(&[comment_props()])
            .extension()
    });
}
