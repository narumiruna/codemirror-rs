use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::{
    language::markdown::{
        MarkdownUnitCodeParser, MarkdownUnitSyntax, markdown_code_worker_utf16,
        markdown_syntax_utf16, markdown_utf16_with_code_language_resolver,
    },
    language_data::java_language,
};
use codemirror_state::{
    Assoc,
    utf16::{
        ChangeSpec, EditorSelection, EditorState, TextInput, TransactionChanges, TransactionSpec,
    },
};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};
use std::sync::Arc;

fn check(
    s: &EditorState,
    previous: Option<&MarkdownUnitSyntax>,
    want: &Value,
) -> Arc<MarkdownUnitSyntax> {
    let syntax = markdown_syntax_utf16(s).unwrap().unwrap();
    let [mount] = syntax.code_overlays() else {
        panic!("missing mount")
    };
    let parts = mount.included_ranges();
    let data = |offset| {
        s.language_data_at::<CommentTokens>("commentTokens", offset, Assoc::Before)
            .unwrap()
            .iter()
            .map(|t| t.line.as_deref().map(String::from_utf16_lossy))
            .collect::<Vec<_>>()
    };
    assert_eq!(json!(data(parts[0].end + 1)), want["gapData"]);
    assert_eq!(json!(data(parts[1].start + 2)), want["bodyData"]);
    assert_eq!(
        json!(parts.iter().map(|p| [p.start, p.end]).collect::<Vec<_>>()),
        want["segments"]
    );
    assert_eq!(json!(syntax.parsed_to()), want["coverage"]);
    let prior = previous
        .into_iter()
        .flat_map(|p| p.code_overlays()[0].tree().raw().wast_objects())
        .collect::<Vec<_>>();
    let mut shared = vec![];
    let mut hash = 2166136261u32;
    for (i, o) in mount.tree().raw().wast_objects().enumerate() {
        if let Some(j) = prior.iter().position(|p| o.same_object(p)) {
            shared.push([i, j]);
        }
        for w in [
            o.depth() as u32,
            o.term().map_or(u32::MAX, u32::from),
            o.range().start as u32,
            o.range().len() as u32,
        ] {
            hash = (hash ^ w).wrapping_mul(16777619);
        }
        for w in o.words().iter().flatten() {
            hash = (hash ^ u32::from(*w)).wrapping_mul(16777619);
        }
    }
    assert_eq!(json!(hash), want["physical"], "layout {want}");
    assert_eq!(json!(shared), want["shared"], "identity {want}");
    syntax
}

#[test]
fn quoted_java_mount_preserves_physical_donors_and_routes_services_around_gaps() {
    let row: Value = serde_json::from_str(include_str!("fixtures/java_fence_host.jsonl")).unwrap();
    let doc = row["doc"]
        .as_str()
        .unwrap()
        .encode_utf16()
        .collect::<Vec<_>>();
    let ext = markdown_utf16_with_code_language_resolver(
        Default::default(),
        Arc::new(|_| Some(MarkdownUnitCodeParser::Java(java_language().clone()))),
        None,
    );
    let s = EditorState::new_with_extensions(
        TextInput::Units(&doc),
        EditorSelection::single(0, 0),
        ext,
    )
    .unwrap();
    let mut view = EditorView::new(s.clone());
    let worker = markdown_code_worker_utf16();
    let initial = check(&s, None, &row["stages"][0]);
    let change = |view: &mut EditorView, range, replacement: &str| {
        let units = replacement.encode_utf16().collect::<Vec<_>>();
        view.dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range,
                insert: TextInput::Units(&units),
            }])),
            ..Default::default()
        }])
        .unwrap();
    };
    change(&mut view, 0..5, "heading");
    let partial = check(view.state(), Some(&initial), &row["stages"][1]);
    let ticket = worker.pending(&view).unwrap().unwrap();
    worker
        .run(&mut view, &ticket, usize::MAX, ())
        .unwrap()
        .unwrap();
    let full = check(view.state(), Some(&partial), &row["stages"][2]);
    let from = row["from"].as_u64().unwrap() as usize;
    change(&mut view, from..from + 3, "four");
    check(view.state(), Some(&full), &row["after"]);
    check(&s, None, &row["stages"][0]);
}
