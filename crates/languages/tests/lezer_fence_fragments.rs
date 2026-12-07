use codemirror_languages::{
    language::markdown::{
        MarkdownUnitCodeConfig, MarkdownUnitCodeParser, MarkdownUnitSyntax,
        markdown_code_worker_utf16, markdown_syntax_utf16,
        markdown_utf16_with_code_language_resolver, markdown_utf16_with_code_languages,
    },
    language_data::{go_language, lezer_language, rust_language},
};
use codemirror_state::utf16::{
    ChangeSpec, EditorSelection, EditorState, TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};
use std::sync::Arc;

#[test]
fn grammar_fragments_follow_the_edited_fence_and_its_included_ranges() {
    replay(
        "lezer",
        include_str!("fixtures/lezer_fence_fragments.jsonl"),
    );
}

#[test]
fn rust_fragments_follow_the_edited_fence_and_its_included_ranges() {
    replay("rust", include_str!("fixtures/rust_fence_fragments.jsonl"));
}

#[test]
fn go_fragments_follow_the_edited_fence_and_its_included_ranges() {
    replay("go", include_str!("fixtures/go_fence_fragments.jsonl"));
}

fn replay(language: &str, fixture: &str) {
    let rows: Vec<Value> = fixture
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let mut remaining = rows.as_slice();
    while !remaining.is_empty() {
        let size = remaining[1..]
            .iter()
            .position(|r| r["step"] == "start")
            .map_or(remaining.len(), |n| n + 1);
        let (group, next) = remaining.split_at(size);
        remaining = next;
        let row = &group[0];
        let token = row["token"]
            .as_str()
            .unwrap()
            .repeat(row["repeat"].as_u64().unwrap() as usize);
        let quote = row["quote"].as_str().unwrap();
        let strict = Some(row["strict"] == true);
        let (body, head, tail, fence, inner) = if language == "go" {
            (
                format!("func main() {{ {token} }};"),
                "func head() {};",
                "func end() {};",
                "```go",
                MarkdownUnitCodeParser::Go(go_language().configure(strict, None)),
            )
        } else if language == "rust" {
            (
                format!("fn main() {{ {token} }}"),
                "fn head() {}",
                "fn end() {}",
                "```rust",
                MarkdownUnitCodeParser::Rust(rust_language().configure(strict, None)),
            )
        } else {
            (
                format!("One {{ ( {token} x ) }}"),
                "@top Main { 'head' }",
                "Tail { 'end' }",
                "```lezer",
                MarkdownUnitCodeParser::Lezer(lezer_language().configure(strict, None)),
            )
        };
        let source = "intro\n\n".to_owned()
            + &[fence, head, &body, tail, "```"]
                .map(|s| format!("{quote}{s}"))
                .join("\n");
        // A statically selected language and a callback both use the same
        // mixed parse and worker; the callback itself is not needed to stage.
        let ext = if row["strict"] == true {
            markdown_utf16_with_code_languages(
                Default::default(),
                MarkdownUnitCodeConfig {
                    code_languages: Arc::new([(fence[3..].encode_utf16().collect(), inner)]),
                    default_code_language: None,
                },
            )
        } else {
            markdown_utf16_with_code_language_resolver(
                Default::default(),
                Arc::new(move |_| Some(inner.clone())),
                None,
            )
        };
        let mut view = EditorView::new(
            EditorState::new_with_extensions(
                TextInput::Units(&source.encode_utf16().collect::<Vec<_>>()),
                EditorSelection::single(0, 0),
                ext,
            )
            .unwrap(),
        );
        let mut prior: Option<Arc<MarkdownUnitSyntax>> = None;
        for row in group {
            if row["step"] == "full" {
                let worker = markdown_code_worker_utf16();
                if let Some(ticket) = worker.pending(&view).unwrap() {
                    assert!(
                        worker
                            .run(&mut view, &ticket, usize::MAX, ())
                            .unwrap()
                            .unwrap()
                            .published
                    );
                }
            }
            if let Some(change) = row["change"].as_array() {
                let edits = [ChangeSpec {
                    range: change[0].as_u64().unwrap() as usize
                        ..change[1].as_u64().unwrap() as usize,
                    insert: TextInput::Units(
                        &change[2]
                            .as_str()
                            .unwrap()
                            .encode_utf16()
                            .collect::<Vec<_>>(),
                    ),
                }];
                view.dispatch(&[TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&edits)),
                    ..Default::default()
                }])
                .unwrap();
            }
            let tree = markdown_syntax_utf16(view.state()).unwrap().unwrap();
            let case = (&row["step"], quote, &row["strict"]);
            assert_eq!(json!(tree.parsed_to()), row["coverage"], "{case:?}");
            let [overlay] = tree.code_overlays() else {
                panic!("{case:?}: missing mount")
            };
            let ranges: Vec<_> = overlay
                .included_ranges()
                .iter()
                .map(|r| [r.start, r.end])
                .collect();
            assert_eq!(json!(ranges), row["ranges"], "{case:?}");
            let old: Vec<_> = prior
                .iter()
                .flat_map(|p| p.code_overlays()[0].tree().raw().wast_objects())
                .collect();
            let mut shapes = Vec::new();
            let mut shared = Vec::new();
            for (i, o) in overlay.tree().raw().wast_objects().enumerate() {
                let hash = if o.term().is_some() {
                    0
                } else {
                    o.words().iter().flatten().fold(2166136261u32, |h, &w| {
                        (h ^ u32::from(w)).wrapping_mul(16777619)
                    })
                };
                shapes.push(json!([
                    o.depth(),
                    o.term().map_or(-1, i32::from),
                    o.range().start,
                    o.range().end,
                    hash
                ]));
                if let Some(j) = old.iter().position(|p| o.same_object(p)) {
                    shared.push([i, j]);
                }
            }
            assert_eq!(json!(shapes), row["shapes"], "{case:?} layout");
            assert_eq!(json!(shared), row["shared"], "{case:?} shared");
            prior = Some(tree);
        }
    }
}
