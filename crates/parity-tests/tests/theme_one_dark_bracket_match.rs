use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Compartment, EditorSelection, EditorState, Extension, Precedence,
    Transaction,
    language::brackets::{bracket_matching, state_bracket_match_decorations},
    theme_one_dark::{
        Color, MatchOutline, MatchPaint, MatchPaintRole, Stroke, bracket_match_paint,
        dark_appearance, dark_appearance_enabled, match_paint, one_dark_theme,
        override_match_paint,
    },
    view::EditorView,
};
use serde_json::{Value, json};

fn rule(role: MatchPaintRole, background: Option<u32>, outline: Option<MatchOutline>) -> Extension {
    override_match_paint(
        role,
        MatchPaint {
            background: background.map(Color::from_rgba32),
            outline,
        },
    )
}

fn outline(color: u32) -> Option<MatchOutline> {
    Some(MatchOutline::Solid(Stroke {
        width_px: 2,
        color: Color::from_rgba32(color),
    }))
}

fn rgba(color: Color) -> String {
    format!("{:08x}", color.rgba32())
}

#[test]
fn stock_bracket_marks_follow_focus_and_the_paint_cascade() {
    use MatchPaintRole::*;

    let general = Extension::group([
        rule(MatchingBracket, Some(0x7050_60c0), outline(0xabcd_efff)),
        rule(NonmatchingBracket, Some(0x8040_60ff), outline(0xfedc_baff)),
    ])
    .with_precedence(Precedence::High);
    let focused = Extension::group([
        rule(FocusedMatchingBracket, Some(0x3090_c0b0), None),
        rule(FocusedNonmatchingBracket, None, Some(MatchOutline::Hidden)),
    ])
    .with_precedence(Precedence::Low);
    let reset = rule(FocusedMatchingBracket, Some(0), Some(MatchOutline::Hidden))
        .with_precedence(Precedence::High);
    let mut rows = include_str!("fixtures/one_dark_bracket_match_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    assert_eq!(rows.clone().count(), 11);
    let doc = setup["doc"].as_str().unwrap();
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        doc,
        Extension::group([
            ALLOW_MULTIPLE_SELECTIONS.of(true),
            slot.of(Extension::default()),
        ]),
    )
    .unwrap();
    let selection = EditorSelection::from_utf16_json(&setup["selection"], state.text()).unwrap();
    state
        .update(Transaction::default().with_selection(selection.clone()))
        .unwrap();
    let mut view = EditorView::new(state);
    let baseline = (view.revision(), view.undo_depth(), view.redo_depth());

    let mut differences = Vec::new();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let focus = row["focus"].as_bool().unwrap();
        view.set_focus(focus, ()).unwrap();
        let config = Extension::group(row["layers"].as_array().unwrap().iter().map(|layer| {
            match layer.as_str().unwrap() {
                "brackets" => bracket_matching(Default::default()),
                "dark" => dark_appearance(),
                "theme" => one_dark_theme(),
                "general" => general.clone(),
                "focused" => focused.clone(),
                "reset" => reset.clone(),
                layer => panic!("unexpected fixture layer: {layer}"),
            }
        }));
        view.update(
            Transaction::default().with_effects([slot.reconfigure(config)]),
            (),
            |_| (None, ()),
        )
        .unwrap();
        let state = view.state();
        assert_eq!(state.text().as_str(), doc, "{name}");
        assert_eq!(state.selection(), &selection, "{name}");
        assert_eq!(view.focused(), focus, "{name}");
        assert_eq!(dark_appearance_enabled(state), row["dark"], "{name}");
        assert_eq!(
            (view.revision(), view.undo_depth(), view.redo_depth()),
            baseline,
            "{name}"
        );

        let marks = state_bracket_match_decorations(state).unwrap();
        let actual: Vec<_> = marks.iter(0).map(|mark| {
            let matched = match mark.value.class() {
                "cm-matchingBracket" => true,
                "cm-nonmatchingBracket" => false,
                class => panic!("unexpected bracket mark: {class}"),
            };
            let paint = bracket_match_paint(state, matched, view.focused());
            let outline = match paint.outline {
                Some(MatchOutline::Solid(stroke)) => Some(json!([stroke.width_px, rgba(stroke.color)])),
                _ => None,
            };
            json!({"at": doc[..mark.from].encode_utf16().count(), "text": &doc[mark.from..mark.to],
                "matched": matched, "background": rgba(paint.background.unwrap_or(Color::from_rgba32(0))),
                "outline": outline})
        }).collect();
        if json!(actual) != row["marks"] {
            differences.push(format!(
                "{name}: got {}; expected {}",
                json!(actual),
                row["marks"]
            ));
        }
        if name == "light-focused" {
            assert_eq!(
                match_paint(state, FocusedMatchingBracket),
                MatchPaint::default()
            );
            assert_eq!(
                match_paint(state, FocusedNonmatchingBracket),
                MatchPaint::default()
            );
        } else if name == "one-dark-blurred" {
            for matched in [true, false] {
                assert_eq!(
                    bracket_match_paint(state, matched, view.focused()),
                    MatchPaint::default()
                );
            }
        } else if name == "focus-reset" {
            assert_eq!(
                bracket_match_paint(state, true, view.focused()),
                MatchPaint {
                    background: Some(Color::from_rgba32(0)),
                    outline: Some(MatchOutline::Hidden),
                }
            );
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
