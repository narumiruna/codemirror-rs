use codemirror_language::StreamSettings;
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text, utf16};
use codemirror_stream_parser::TokenizeError;
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/cmake_supplementary_prefix.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn matches_pinned_cmake_tokens_after_supplementary_prefixes() {
    for case in cases() {
        let source = case["source"].as_str().unwrap();
        let units = source
            .replace("\r\n", "\n")
            .encode_utf16()
            .collect::<Vec<_>>();
        let doc = LegacyMode::CMake
            .parse_utf16(utf16::Text::from_units(&units).unwrap(), Default::default())
            .unwrap();
        let tokens = doc
            .raw_tokens()
            .unwrap()
            .into_iter()
            .map(|t| json!([t.range.start, t.range.end, t.style]))
            .collect::<Vec<_>>();
        assert_eq!(json!(tokens), case["tokens"], "{}", case["id"]);
    }
}

#[test]
fn byte_editor_render_preserves_the_original_text_and_both_unit_boundaries() {
    let bmp = cases().find(|case| case["id"] == "edit-bmp").unwrap();
    let pair = cases()
        .find(|case| case["id"] == "edit-supplementary")
        .unwrap();
    let mode = LegacyMode::from_export("@codemirror/legacy-modes/mode/cmake", "cmake").unwrap();
    let settings = StreamSettings::default();
    let mut text = Text::new(bmp["source"].as_str().unwrap());
    let at = text.as_str().find('β').unwrap();
    for (case, old, new) in [(&bmp, 'β', '🧪'), (&pair, '🧪', 'β'), (&bmp, 'β', 'β')] {
        let rendered = mode.render(&text, settings).unwrap();
        let def = rendered
            .iter()
            .find(|s| {
                s.tags.iter().any(|t| {
                    t.modifiers()
                        .contains(&codemirror_language::TagModifier::Definition)
                })
            })
            .unwrap();
        let pin = case["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t[2] == "def")
            .unwrap();
        assert_eq!(
            json!([def.units.start, def.units.end]),
            json!([pin[0], pin[1]])
        );
        if old == '🧪' {
            assert!(def.bytes.is_none());
            assert!(
                matches!(mode.language().parse(text.clone(), settings), Err(TokenizeError::NoProgress {position}) if position == at)
            );
        } else {
            let bytes = def.bytes.clone().unwrap();
            assert_eq!(text.slice(bytes), Some("βmessage"));
        }
        assert_eq!(text.as_str(), case["source"].as_str().unwrap());
        ChangeSet::single(Change::new(at..at + old.len_utf8(), new.to_string()))
            .unwrap()
            .apply_to(&mut text)
            .unwrap();
    }
}
