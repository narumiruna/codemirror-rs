use std::sync::Arc;

use codemirror_languages::{
    language::markdown::{
        MarkdownUnitCodeParser, MarkdownUnitSyntax, markdown_code_worker_utf16,
        markdown_syntax_utf16, markdown_utf16_with_code_language_resolver,
    },
    language_data::cpp_language,
};
use codemirror_state::utf16::{ChangeSpec, EditorSelection, EditorState, TextInput};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};

fn physical(current: &MarkdownUnitSyntax, old: Option<&MarkdownUnitSyntax>, pin: &Value) {
    let [code] = current.code_overlays() else {
        panic!("missing C++")
    };
    assert_eq!(json!(current.parsed_to()), pin["coverage"]);
    assert_eq!(
        json!(
            code.included_ranges()
                .iter()
                .map(|r| [r.start, r.end])
                .collect::<Vec<_>>()
        ),
        pin["segments"]
    );
    let donor = old
        .into_iter()
        .flat_map(|s| s.code_overlays()[0].tree().raw().wast_objects())
        .collect::<Vec<_>>();
    let mut shared = Vec::new();
    let mut hash = 2166136261u32;
    for (i, obj) in code.tree().raw().wast_objects().enumerate() {
        if let Some(j) = donor.iter().position(|o| obj.same_object(o)) {
            shared.push([i, j]);
        }
        for w in [
            obj.depth() as u32,
            obj.term().map_or(u32::MAX, u32::from),
            obj.range().start as u32,
            obj.range().len() as u32,
        ]
        .into_iter()
        .chain(obj.words().iter().flatten().map(|w| u32::from(*w)))
        {
            hash = (hash ^ w).wrapping_mul(16777619);
        }
    }
    assert_eq!(
        json!(hash),
        pin["physical"],
        "physical layout at {}",
        current.parsed_to()
    );
    assert_eq!(
        json!(shared),
        pin["shared"],
        "shared objects at {}",
        current.parsed_to()
    );
}

#[test]
fn quoted_cpp_mount_keeps_the_pinned_donors_after_edits() {
    let r: Value = serde_json::from_str(include_str!("fixtures/cpp_fence_host.jsonl")).unwrap();
    let units = r["doc"]
        .as_str()
        .unwrap()
        .encode_utf16()
        .collect::<Vec<_>>();
    let ext = markdown_utf16_with_code_language_resolver(
        Default::default(),
        Arc::new(|_| Some(MarkdownUnitCodeParser::Cpp(cpp_language().clone()))),
        None,
    );
    let s = EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(0, 0),
        ext,
    )
    .unwrap();
    let syntax = |s: &EditorState| markdown_syntax_utf16(s).unwrap().unwrap();
    let retained = syntax(&s);
    physical(&retained, None, &r["stages"][0]);
    let edit = |s: &EditorState, range, replacement: &str| {
        s.update_specs(
            &[ChangeSpec {
                range,
                insert: TextInput::Units(&replacement.encode_utf16().collect::<Vec<_>>()),
            }],
            None,
        )
        .unwrap()
        .state
    };
    let prefix = edit(&s, 0..5, "heading");
    let partial = syntax(&prefix);
    physical(&partial, Some(&retained), &r["stages"][1]);
    let mut view = EditorView::new(prefix);
    let worker = markdown_code_worker_utf16();
    let ticket = worker.pending(&view).unwrap().unwrap();
    worker
        .run(&mut view, &ticket, usize::MAX, ())
        .unwrap()
        .unwrap();
    let full = syntax(view.state());
    physical(&full, Some(&partial), &r["stages"][2]);
    let from = r["from"].as_u64().unwrap() as usize;
    let warm = edit(view.state(), from..from + 3, "four");
    physical(&syntax(&warm), Some(&full), &r["after"]);
    physical(&retained, None, &r["stages"][0]);
}
