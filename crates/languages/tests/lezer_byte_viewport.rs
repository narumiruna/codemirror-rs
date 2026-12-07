use codemirror_languages::language_data::{lezer_language, viewport::LrViewportExt};
use codemirror_state::{Change, ChangeSet, EditorState, Transaction};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

#[test]
fn byte_viewports_retain_exact_unit_objects_across_edits() {
    let cases = include_str!("fixtures/lezer_byte_viewport.jsonl");
    for strict in [false, true] {
        for n in [320, 690] {
            let mut source = format!(
                "// 🦀 grammar\r\n@top Main {{ One }}\r\nOne {{ ( {} X ) }}\r\nTail {{ \"猫\" }}",
                "@digit | ".repeat(n)
            );
            let config = lezer_language().configure(Some(strict), None);
            let mut view = EditorView::<()>::new(
                EditorState::with_extensions(&source, config.viewport_extension().unwrap())
                    .unwrap(),
            );
            let mut previous =
                None::<std::sync::Arc<codemirror_languages::language::lezer::LrParseOutput>>;
            for line in cases
                .lines()
                .map(|s| serde_json::from_str::<Value>(s).unwrap())
                .filter(|v| v["strict"] == strict && v["n"] == n)
            {
                let case = (&line["stage"], n, strict);
                if let Some(c) = line["change"].as_array() {
                    let find = c[0].as_str().unwrap();
                    let insert = c[1].as_str().unwrap();
                    let start = source.find(find).unwrap();
                    let range = start..start + find.len();
                    let changes = ChangeSet::single(Change::new(range.clone(), insert)).unwrap();
                    view.update(Transaction::new(changes), (), |_| (None, ()))
                        .unwrap();
                    source.replace_range(range, insert);
                }
                assert!(
                    view.force_lezer_parsing(source.len(), 96000).unwrap(),
                    "{case:?}"
                );
                let out = view.lezer_syntax_tree(source.len()).unwrap();
                let old: Vec<_> = previous
                    .iter()
                    .flat_map(|v| v.fragment_tree_utf16.as_ref().unwrap().wast_objects())
                    .collect();
                let mut layout = Vec::new();
                let mut shared = Vec::new();
                for (i, o) in out
                    .fragment_tree_utf16
                    .as_ref()
                    .unwrap()
                    .wast_objects()
                    .enumerate()
                {
                    let h = if o.term().is_some() {
                        0
                    } else {
                        o.words().iter().flatten().fold(2166136261u32, |h, w| {
                            (h ^ u32::from(*w)).wrapping_mul(16777619)
                        })
                    };
                    layout.push(json!([
                        o.depth(),
                        o.term().map_or(-1, i32::from),
                        o.range().start,
                        o.range().end,
                        h
                    ]));
                    if let Some(j) = old.iter().position(|p| p.same_object(&o)) {
                        shared.push([i, j]);
                    }
                }
                assert_eq!(json!(layout), line["layout"], "{case:?} layout");
                assert_eq!(json!(shared), line["shared"], "{case:?} identities");
                let unit =
                    |byte| source[..byte].replace("\r\n", "\n").encode_utf16().count() as u32;
                let mut todo = vec![out.tree.root()];
                let mut count = 0;
                let mut h = 2166136261u32;
                while let Some(node) = todo.pop() {
                    count += 1;
                    let span = node.range();
                    for x in [u32::from(node.term()), unit(span.start), unit(span.end)] {
                        h = (h ^ x).wrapping_mul(16777619);
                    }
                    todo.extend(node.children().rev());
                }
                assert_eq!(
                    json!([count, h]),
                    line["named"],
                    "{case:?} projected ranges"
                );
                previous = Some(out);
            }
        }
    }
}
