use codemirror_rs::{
    Assoc, EditorSelection, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
    language_data::{NativeLanguage, lezer_extension, lezer_language},
    utf16,
    view::{EditorView, LrViewportExt},
};
use serde_json::{Value, json};

const LEZER: NativeLanguage = NativeLanguage::LezerGrammar;

fn cases() -> impl Iterator<Item = (String, Value)> {
    include_str!("fixtures/lezer_bracket_line_policy.jsonl")
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            let count = row["count"].as_u64().unwrap() as usize;
            let breaks = row["breaks"].as_u64().unwrap() as usize;
            (
                format!(
                    "R {{ $[ ({}{}) ] }}",
                    "😀".repeat(count),
                    "\r\n".repeat(breaks)
                ),
                row,
            )
        })
}

#[test]
fn byte_bracket_scans_follow_the_lezer_line_policy() {
    for (source, row) in cases() {
        let separator = row["separator"].as_str();
        let policy = separator.map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into()));
        for probe in row["probes"].as_array().unwrap() {
            let pos = probe["bytePos"].as_u64().unwrap() as usize;
            let distance = probe["distance"].as_u64().unwrap() as usize;
            for viewport in [false, true] {
                let language = if viewport {
                    lezer_language().viewport_extension().unwrap()
                } else {
                    lezer_extension()
                };
                let mut state = EditorState::with_extensions(
                    &source,
                    Extension::group([
                        language,
                        policy.clone(),
                        bracket_matching(BracketMatchingOptions {
                            max_scan_distance: (distance != 0).then_some(distance),
                            ..Default::default()
                        }),
                    ]),
                )
                .unwrap();
                state
                    .update(
                        Transaction::default().with_selection(EditorSelection::single(pos, pos)),
                    )
                    .unwrap();
                let mut view = EditorView::<()>::new(state);
                if viewport {
                    assert!(view.force_lr_parsing(LEZER, source.len(), 8_192).unwrap());
                }
                let state = view.state();
                let cr = source.find('\r').unwrap();
                assert_eq!(state.text().as_str(), source);
                assert!(state.text().splits_raw_crlf(cr + 1));
                let hits = state_bracket_matches(state).unwrap();
                assert!(hits.len() <= 1);
                let actual = hits.first().map(|hit| {
                    json!([
                        [hit.start.start, hit.start.end],
                        hit.end.as_ref().map(|end| [end.start, end.end]),
                        hit.matched
                    ])
                });
                assert_eq!(
                    json!(actual),
                    probe["byteHit"],
                    "separator={separator:?}, viewport={viewport}, probe={probe}"
                );
            }
        }
    }
}

#[test]
fn exact_unit_scans_are_a_control() {
    use utf16::language::{BracketConfig, match_brackets};

    for (source, row) in cases() {
        let separator = row["separator"].as_str().unwrap_or_default();
        let separator: Vec<_> = separator.encode_utf16().collect();
        let source: Vec<_> = source.encode_utf16().collect();
        let state = utf16::EditorState::new_with_extensions(
            utf16::TextInput::Units(&source),
            utf16::EditorSelection::single(0, 0),
            utf16::Extension::group([
                lezer_language().utf16_extension(),
                utf16::StateConfig::new(&separator, false).into(),
            ]),
        )
        .unwrap();
        for probe in row["probes"].as_array().unwrap() {
            let at = probe["unitPos"].as_u64().unwrap() as usize;
            let side = if probe["dir"] == 1 {
                Assoc::After
            } else {
                Assoc::Before
            };
            let hit = match_brackets(
                &state,
                at,
                side,
                BracketConfig {
                    max_scan_distance: probe["distance"].as_u64().unwrap() as usize,
                    ..Default::default()
                },
            )
            .unwrap();
            let actual = hit.map(|hit| {
                json!([
                    [hit.start.start, hit.start.end],
                    hit.end.map(|end| [end.start, end.end]),
                    hit.matched
                ])
            });
            assert_eq!(json!(actual), probe["unitHit"], "probe={probe}");
        }
    }
}
