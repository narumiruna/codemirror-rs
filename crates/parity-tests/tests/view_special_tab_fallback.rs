use std::{num::NonZeroUsize, sync::Arc};

use codemirror_rs::{
    EditError, EditorState, Extension, TAB_SIZE, Text,
    view::{
        SpecialCharConfig, SpecialCharWidget, Viewport, special_char_extension,
        special_char_fallback_decorations,
    },
};
use regex::RegexBuilder;
use serde_json::{Value, json};

#[test]
fn tab_replacements_match_the_pinned_browser_fallback() {
    for row in include_str!("fixtures/view_special_tab_fallback.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let source = row["source"].as_str().unwrap();
        let name = row["name"].as_str().unwrap();
        let config = |pattern, case_insensitive| {
            special_char_extension(SpecialCharConfig {
                special_chars: Some(Arc::new(
                    RegexBuilder::new(pattern)
                        .case_insensitive(case_insensitive)
                        .build()
                        .unwrap(),
                )),
                ..Default::default()
            })
        };
        let extension = match name {
            "stock" | "joiner-before-tab" => special_char_extension(SpecialCharConfig::default()),
            "exact-tab-wins" => config("\\t字|字|x\\t", false),
            "sources-not-flags" => config("[y]", true),
            "inactive" => Extension::default(),
            _ => panic!("unknown fixture case {name}"),
        };
        let size = NonZeroUsize::new(row["tabSize"].as_u64().unwrap().try_into().unwrap()).unwrap();
        let state =
            EditorState::with_extensions(source, Extension::group([extension, TAB_SIZE.of(size)]))
                .unwrap();
        let set =
            special_char_fallback_decorations(&state, &Viewport::complete(state.text())).unwrap();
        let marks: Vec<_> = set
            .iter(0)
            .map(|range| match range.value.widget_value().unwrap() {
                SpecialCharWidget::Character(special) => {
                    json!([range.from, range.to, "char", u32::from(special.character)])
                }
                SpecialCharWidget::Tab { columns } => json!([range.from, range.to, "tab", columns]),
            })
            .collect();
        assert_eq!(json!(marks), row["marks"], "{name}, tab size {size}");
        assert_eq!(state.text().as_str(), source);
    }
}

#[test]
fn clipped_view_counts_from_the_line_start_and_checks_byte_boundaries() {
    let state = EditorState::with_extensions(
        "👩‍💻á\tx",
        special_char_extension(SpecialCharConfig::default()),
    )
    .unwrap();
    let tab = state.text().as_str().find('\t').unwrap();
    let viewport = Viewport::around(state.text(), std::iter::once(tab..tab + 1)).unwrap();
    let set = special_char_fallback_decorations(&state, &viewport).unwrap();
    let tabs: Vec<_> = set
        .iter(0)
        .map(|range| range.value.widget_value().unwrap())
        .collect();
    assert_eq!(tabs, [&SpecialCharWidget::Tab { columns: 2 }]);
    let other = Text::new(" ".repeat(tab + 1));
    let invalid = Viewport::around(&other, std::iter::once(1..tab + 1)).unwrap();
    assert_eq!(
        special_char_fallback_decorations(&state, &invalid).unwrap_err(),
        EditError::InvalidRange
    );
}
