use codemirror_rs::{
    EditorState, Extension, LINE_SEPARATOR, Text,
    language::lezer::LrStateExt,
    language_data::{NativeLanguage, cpp_language, json_language},
    view::{EditorView, LrViewportExt},
};
use serde_json::{Value, json};

#[test]
fn published_highlights_clip_at_a_stored_break_after_content_cr() {
    for row in include_str!("fixtures/lr_highlight_stored_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let (language, support) = match name {
            "json" => (
                NativeLanguage::Json,
                json_language().viewport_extension().unwrap(),
            ),
            "cpp" => (NativeLanguage::Cpp, cpp_language().viewport_extension()),
            _ => panic!("unknown language {name}"),
        };
        let lines: Vec<_> = row["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        let ext = Extension::group([
            support,
            LINE_SEPARATOR.of(row["separator"].as_str().unwrap().into()),
        ]);
        let text = Text::from_lines(&lines);
        let state = EditorState::create_from_text(text, None, ext.clone()).unwrap();
        let mut view = EditorView::<()>::new(state);
        let eof = view.state().text().len();
        assert!(view.force_lr_parsing(language, eof, 20_000).unwrap());
        let tag = row["tag"].as_str().unwrap();
        for check in row["checks"].as_array().unwrap() {
            let [from, to]: [usize; 2] = serde_json::from_value(check[0].clone()).unwrap();
            let range = from..to;
            let spans: Vec<_> = view
                .lr_viewport_highlights(language, range.clone())
                .unwrap_or_else(|| panic!("missing {name} highlights at {range:?}"))
                .filter(|span| span.tags.iter().any(|row| row.name() == tag))
                .map(|span| [span.range.start, span.range.end])
                .collect();
            assert_eq!(json!(spans), check[1], "{name} {range:?}");
            assert!(
                view.state()
                    .lr_viewport_highlight_context(language, &range)
                    .is_some()
            );
        }

        let raw = Text::new(lines.join("\n"));
        let raw_seam = raw.as_str().find("\r\n").unwrap() + 1;
        let mut view =
            EditorView::<()>::new(EditorState::create_from_text(raw, None, ext).unwrap());
        let eof = view.state().text().len();
        assert!(view.force_lr_parsing(language, eof, 20_000).unwrap());
        assert!(view.lr_viewport_highlights(language, 0..raw_seam).is_none());
        assert!(
            view.lr_viewport_highlights(language, raw_seam..eof)
                .is_none()
        );
    }
}
