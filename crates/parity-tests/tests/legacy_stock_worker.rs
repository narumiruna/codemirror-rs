//! Exercise the public facade, stock language dispatch, and a published view worker.

use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Text, Transaction,
    language::{StreamLanguage, StreamSettings, StreamViewport, StreamViewportOutput},
    language_data::{NativeLanguage, NativeSyntax},
    legacy_modes::{LegacyExport, LegacyMode},
    view::EditorView,
};
use serde_json::Value;

fn cases() -> impl Iterator<Item = Value> {
    include_str!("../../legacy-modes/tests/fixtures/legacy_edit_matrix.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}
fn mode(path: &Value) -> LegacyMode {
    let Some(LegacyExport::Mode(mode)) = LegacyExport::from_export(
        &format!(
            "@codemirror/legacy-modes/mode/{}",
            path[0].as_str().unwrap()
        ),
        path[1].as_str().unwrap(),
    ) else {
        panic!("not a stock export: {path}")
    };
    mode
}
fn view(mode: LegacyMode, source: &str, settings: StreamSettings) -> EditorView<()> {
    let config = Arc::new(StreamViewport::new(
        Arc::new(StreamLanguage::new(mode)),
        settings,
    ));
    EditorView::new(EditorState::with_extensions(source, config.extension()).unwrap())
}

#[test]
fn published_signed_indentation_matches_dispatch_before_edit_and_repair() {
    let mut count = 0;
    for row in cases().filter(|r| r["signedMode"].is_array()) {
        let mode = mode(&row["signedMode"]);
        let settings = StreamSettings {
            tab_size: 8.try_into().unwrap(),
            indent_unit: 3,
        };
        let source = row["source"].as_str().unwrap();
        let old = row["remove"].as_str().unwrap();
        let at = source.find(old).unwrap();
        let NativeSyntax::Legacy(mut doc) = NativeLanguage::Legacy(mode)
            .parse_with_stream_settings(Text::new(source), settings)
            .unwrap()
        else {
            panic!("not a stock stream parser")
        };
        let mut view = view(mode, source, settings);
        for step in 0..3 {
            let end = view.state().text().len();
            assert!(
                view.force_viewport::<StreamViewport<LegacyMode>>(end, 20)
                    .unwrap()
            );
            let stage = if step == 1 { "after" } else { "before" };
            let expected = row[stage]["indents"][1].as_i64().unwrap() as i128;
            assert_eq!(
                doc.indentation_signed(at, Default::default()).unwrap(),
                Some(expected)
            );
            assert_eq!(
                StreamViewportOutput::indentation_signed(view.state(), at, Default::default())
                    .unwrap(),
                Some(expected)
            );
            assert_eq!(
                StreamViewportOutput::indentation(view.state(), at, Default::default()).unwrap(),
                Some(0)
            );
            if step == 2 {
                break;
            }
            let (remove, insert) = if step == 0 { (old, "x") } else { ("x", old) };
            let changes = ChangeSet::single(Change::new(at..at + remove.len(), insert)).unwrap();
            doc.apply_changes(&changes).unwrap();
            view.update(Transaction::new(changes), (), |_| (None, ()))
                .unwrap();
        }
        count += 1;
    }
    assert_eq!(count, 8);
}

#[test]
fn byte_viewport_rejects_a_split_and_editor_unit_render_matches_the_pin() {
    let row = cases()
        .find(|r| r["unitMode"][0] == "cmake" && r["before"]["spans"][0][0] == 1)
        .unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let source = lines
        .iter()
        .map(|l| String::from_utf16(l).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    let mut view = view(mode(&row["unitMode"]), &source, Default::default());
    assert!(matches!(
        view.force_viewport::<StreamViewport<LegacyMode>>(source.len(), 20),
        Err(codemirror_rs::view::ParseViewportError::Parse(
            codemirror_rs::stream_parser::TokenizeError::NoProgress { position: 0 }
        ))
    ));
    let spans = mode(&row["unitMode"])
        .render(view.state().text(), Default::default())
        .unwrap();
    assert_eq!(spans[0].bytes, None);
    let actual = spans
        .iter()
        .map(|s| {
            serde_json::json!([
                s.units.start,
                s.units.end,
                s.tags
                    .iter()
                    .map(|t| {
                        let mut name = t.name().to_owned();
                        for modifier in t.modifiers() {
                            name.push('.');
                            name.push_str(&format!("{modifier:?}").to_ascii_lowercase());
                        }
                        name
                    })
                    .collect::<Vec<_>>()
            ])
        })
        .collect::<Vec<_>>();
    assert_eq!(serde_json::json!(actual), row["before"]["spans"]);
}
