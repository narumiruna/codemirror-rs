use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Compartment, EditorSelection, EditorState, Extension, Precedence,
    SelectionRange, Transaction,
    language::{
        HighlightPaintRoot,
        brackets::{bracket_matching, state_bracket_match_decorations},
    },
    theme_one_dark::{
        Color, MatchOutline, MatchPaint, MatchPaintRole, Stroke, bracket_match_paint,
        bracket_match_paint_in_root, match_paint, mount_highlight_root, one_dark_theme,
        override_match_paint, update_highlight_root,
    },
};
use serde_json::{Value, json};

const DOC: &str = "() (]";

fn selection() -> EditorSelection {
    EditorSelection::new(
        vec![SelectionRange::new(1, 1), SelectionRange::new(4, 4)],
        0,
    )
    .unwrap()
}

fn open(root: &mut HighlightPaintRoot<'static>, styles: Extension) -> EditorState {
    let mut state = EditorState::with_extensions(
        DOC,
        Extension::group([ALLOW_MULTIPLE_SELECTIONS.of(true), styles]),
    )
    .unwrap();
    state
        .update(Transaction::default().with_selection(selection()))
        .unwrap();
    mount_highlight_root(root, &state);
    state
}

fn reconfigure(
    root: &mut HighlightPaintRoot<'static>,
    state: &mut EditorState,
    slot: &Compartment,
    styles: Extension,
) {
    let before = state.clone();
    state
        .update(Transaction::default().with_effects([slot.reconfigure(styles)]))
        .unwrap();
    update_highlight_root(root, &before, state);
}

fn paint(root: &HighlightPaintRoot<'_>, state: &EditorState, focused: bool) -> Value {
    assert_eq!(state.text().as_str(), DOC);
    assert_eq!(state.selection(), &selection());
    let marks: Vec<_> = state_bracket_match_decorations(state)
        .unwrap()
        .iter(0)
        .map(|mark| (mark.from, mark.to, mark.value.class().to_owned()))
        .collect();
    let actual = [true, false].map(|matched| {
        let (class, ranges) = if matched {
            ("cm-matchingBracket", [(0, 1), (1, 2)])
        } else {
            ("cm-nonmatchingBracket", [(3, 4), (4, 5)])
        };
        assert_eq!(
            marks
                .iter()
                .filter(|(_, _, mark)| mark == class)
                .map(|(from, to, _)| (*from, *to))
                .collect::<Vec<_>>(),
            ranges
        );
        let paint = bracket_match_paint_in_root(root, state, matched, focused);
        let outline = match paint.outline {
            Some(MatchOutline::Solid(stroke)) => {
                Some(json!([stroke.width_px, stroke.color.rgba32()]))
            }
            _ => None,
        };
        json!([paint.background.map_or(0, Color::rgba32), outline])
    });
    assert_eq!(marks.len(), 4);
    json!(actual)
}

fn rule(role: MatchPaintRole, background: Option<u32>, outline: Option<MatchOutline>) -> Extension {
    override_match_paint(
        role,
        MatchPaint {
            background: background.map(Color::from_rgba32),
            outline,
        },
    )
}

fn solid(width_px: u8, rgba: u32) -> Option<MatchOutline> {
    Some(MatchOutline::Solid(Stroke {
        width_px,
        color: Color::from_rgba32(rgba),
    }))
}

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/one_dark_bracket_root_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
}

#[test]
fn focused_bracket_fills_follow_the_mounted_root_order() {
    use MatchPaintRole::*;

    let stock = bracket_matching(Default::default());
    let theme = one_dark_theme().with_precedence(Precedence::Lowest);
    let theme_first = Extension::group([theme.clone(), stock.clone()]);
    let stock_first = Extension::group([stock.clone(), theme.clone()]);
    let general = Extension::group([
        rule(MatchingBracket, Some(0x7050_60c0), solid(2, 0xabcd_efff)),
        rule(NonmatchingBracket, Some(0x8040_60ff), solid(2, 0xfedc_baff)),
    ]);
    let focused = Extension::group([
        rule(FocusedMatchingBracket, Some(0x2468_ac80), None),
        rule(FocusedNonmatchingBracket, Some(0), None),
    ])
    .with_precedence(Precedence::Lowest);
    let host_first = Extension::group([
        general.clone(),
        focused.clone(),
        theme.clone(),
        stock.clone(),
    ]);
    let host_second = Extension::group([general, theme, focused, stock.clone()]);

    let mut rows = rows().filter(|row| row["name"] != "bracket paint");
    for (name, first, second) in [
        ("theme first", theme_first.clone(), stock_first.clone()),
        ("stock first", stock_first, theme_first.clone()),
        ("host first", host_first, host_second),
    ] {
        let mut check = |step: &str, a: Value, other: Option<(&str, Value)>| {
            let mut actual = json!({"name": name, "step": step, "a": a});
            if let Some((editor, value)) = other {
                actual[editor] = value;
            }
            assert_eq!(actual, rows.next().unwrap(), "{name}: {step}");
        };
        let mut root = HighlightPaintRoot::default();
        let slot = Compartment::new();
        let mut a = open(&mut root, slot.of(first.clone()));
        check("opens", paint(&root, &a, true), None);
        let b = open(&mut root, second.clone());
        check("peer joins", paint(&root, &a, true), None);
        drop(b);
        check("peer closes", paint(&root, &a, true), None);

        let mut isolated = HighlightPaintRoot::default();
        let c = open(&mut isolated, first.clone());
        check(
            "independent root",
            paint(&root, &a, true),
            Some(("c", paint(&isolated, &c, true))),
        );
        drop(c);

        for styles in [second, first] {
            reconfigure(&mut root, &mut a, &slot, styles);
        }
        check("A remounts", paint(&root, &a, true), None);
        if name == "host first" {
            check("A blurs", paint(&root, &a, false), None);
            let d = open(&mut root, theme_first.clone());
            check(
                "host still scoped",
                paint(&root, &a, true),
                Some(("d", paint(&root, &d, true))),
            );
        }
        reconfigure(&mut root, &mut a, &slot, stock.clone());
        check("A drops theme and overrides", paint(&root, &a, true), None);
    }
    assert!(rows.next().is_none());
}

#[test]
fn bracket_general_fills_and_outlines_follow_the_mounted_root_order() {
    use MatchPaintRole::*;

    let hidden = Some(MatchOutline::Hidden);
    let paint_a = Extension::group([
        rule(MatchingBracket, Some(0x7050_60c0), solid(2, 0xabcd_efff)),
        rule(NonmatchingBracket, Some(0), hidden),
    ]);
    let paint_b = Extension::group([
        rule(MatchingBracket, Some(0), hidden),
        rule(NonmatchingBracket, Some(0x8040_60ff), solid(2, 0xfedc_baff)),
    ]);
    let outline_a = Extension::group([
        rule(FocusedMatchingBracket, None, hidden),
        rule(FocusedNonmatchingBracket, None, solid(1, 0x6543_21ff)),
    ])
    .with_precedence(Precedence::Low);
    let outline_b = Extension::group([
        rule(FocusedMatchingBracket, None, solid(1, 0x1234_56ff)),
        rule(FocusedNonmatchingBracket, None, hidden),
    ])
    .with_precedence(Precedence::Low);
    let stock = Extension::group([
        one_dark_theme().with_precedence(Precedence::Lowest),
        bracket_matching(Default::default()),
    ]);
    let first = Extension::group([
        paint_a.clone(),
        paint_b.clone(),
        outline_a.clone(),
        outline_b.clone(),
        stock.clone(),
    ]);
    let second = Extension::group([paint_b, paint_a, outline_b, outline_a, stock.clone()]);
    let mut root = HighlightPaintRoot::default();
    let target_slot = Compartment::new();
    let peer_slot = Compartment::new();
    let mut a = open(&mut root, target_slot.of(first.clone()));
    let local = |state: &EditorState| {
        [
            MatchingBracket,
            NonmatchingBracket,
            FocusedMatchingBracket,
            FocusedNonmatchingBracket,
        ]
        .map(|role| match_paint(state, role))
    };
    let original = local(&a);
    let both = |root: &HighlightPaintRoot<'_>, state: &EditorState| json!({"blurred": paint(root, state, false), "focused": paint(root, state, true)});
    let mut rows = rows().filter(|row| row["name"] == "bracket paint");
    let mut differences = Vec::new();
    let mut check = |step, a, peers: Option<(Value, Value)>| {
        let mut actual = json!({"name": "bracket paint", "step": step, "a": a});
        if let Some((c, d)) = peers {
            actual["c"] = c;
            actual["d"] = d;
        }
        let expected = rows.next().unwrap();
        if actual != expected {
            differences.push(format!("{step}: got {actual}, expected {expected}"));
        }
    };
    check("opens", both(&root, &a), None);
    let mut b = open(&mut root, peer_slot.of(second.clone()));
    check("peer joins", both(&root, &a), None);
    reconfigure(&mut root, &mut b, &peer_slot, first.clone());
    check("peer reverses order", both(&root, &a), None);
    reconfigure(&mut root, &mut b, &peer_slot, second);
    check("peer restores its order", both(&root, &a), None);
    drop(b);
    check("peer closes", both(&root, &a), None);
    assert_eq!(local(&a), original);
    for (matched, base, focused) in [(true, 0, 2), (false, 1, 3)] {
        assert_eq!(bracket_match_paint(&a, matched, false), original[base]);
        assert_eq!(bracket_match_paint(&a, matched, true), original[focused]);
    }

    let mut isolated = HighlightPaintRoot::default();
    let c = open(&mut isolated, first);
    let d = open(&mut root, stock.clone());
    check(
        "independent root and unstyled peer",
        both(&root, &a),
        Some((both(&isolated, &c), both(&root, &d))),
    );
    reconfigure(&mut root, &mut a, &target_slot, stock);
    check("A drops overrides", both(&root, &a), None);
    assert!(rows.next().is_none());
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
