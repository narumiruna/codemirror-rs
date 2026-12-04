use codemirror_rs::{
    EditorState, Extension, Precedence,
    language::brackets::{BracketMatchingOptions, bracket_matching},
    theme_one_dark::{
        Color, MatchPaint, MatchPaintRole, bracket_match_paint, match_paint, one_dark_theme,
        override_match_paint,
    },
};
use serde_json::Value;

#[test]
fn focused_bracket_backgrounds_share_rank_with_the_lowest_base_rule() {
    let base = bracket_matching(BracketMatchingOptions::default());
    let theme = one_dark_theme();
    let custom = override_match_paint(
        MatchPaintRole::FocusedMatchingBracket,
        MatchPaint {
            background: Some(Color::from_rgba32(0x2468_ac80)),
            outline: None,
        },
    );
    let lowest = |extensions| Extension::group(extensions).with_precedence(Precedence::Lowest);
    for line in include_str!("fixtures/one_dark_bracket_base_rank_browser.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let step = row["step"].as_str().unwrap();
        let config = match step {
            "base only" => base.clone(),
            "base stays lowest inside a default group" => {
                Extension::group([base.clone(), theme.clone()])
            }
            "base before theme at lowest" => lowest(vec![base.clone(), theme.clone()]),
            "theme before base at lowest" => lowest(vec![theme.clone(), base.clone()]),
            "default override after lowest group" => {
                Extension::group([lowest(vec![base.clone(), theme.clone()]), custom.clone()])
            }
            "lowest override after base" => {
                lowest(vec![base.clone(), custom.clone(), theme.clone()])
            }
            "lowest override before base" => {
                lowest(vec![custom.clone(), base.clone(), theme.clone()])
            }
            _ => panic!("unexpected step {step}"),
        };
        let state = EditorState::with_extensions("()", config).unwrap();
        for (matched, name) in [(true, "matching"), (false, "nonmatching")] {
            let focused = bracket_match_paint(&state, matched, true);
            assert_eq!(
                focused.background.unwrap().rgba32(),
                row[name].as_u64().unwrap() as u32,
                "{step}: {name}"
            );
            assert!(
                bracket_match_paint(&state, matched, false)
                    .background
                    .is_none(),
                "{step}: {name}"
            );
        }
        if step == "base before theme at lowest" {
            let declared = match_paint(&state, MatchPaintRole::FocusedMatchingBracket);
            assert_eq!(declared.background.unwrap().rgba32(), 0xbad0_f847);
        }
    }
}
