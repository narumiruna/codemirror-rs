use codemirror_rs::{
    Precedence,
    autocomplete::utf16::autocompletion,
    language::HighlightPaintRoot,
    theme_one_dark::{MatchOutline, MatchPaint, MatchPaintRole, Stroke},
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
        language::{bracket_matching, code_folding},
        search,
        theme_one_dark::*,
        view::tooltips::{SHOW_TOOLTIP, Tooltip},
    },
    view::stock_paint::{BasePaint, PaintLayer, ViewPaint, utf16::PAINT_LAYERS},
};

fn state(extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(&"one(x) one\nfold me".encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(3, 3),
        extension,
    )
    .unwrap()
}

fn features() -> [Extension; 6] {
    [
        code_folding(),
        search::extension(search::SearchConfig::default()),
        search::selection_match_extension(search::SelectionMatchConfig {
            highlight_word_around_cursor: Some(true),
            ..Default::default()
        }),
        bracket_matching(Default::default()),
        SHOW_TOOLTIP.of(Some(Tooltip::new(3))),
        autocompletion(),
    ]
}

#[test]
fn stock_entrypoints_register_their_own_base_once() {
    use BasePaint::*;
    for ((first, second), bases) in features().into_iter().zip(features()).zip([
        &[Fold][..],
        &[Find],
        &[SelectionMatch],
        &[Brackets],
        &[Tooltip],
        &[Tooltip, Completion],
    ]) {
        let theme = one_dark_theme().with_precedence(Precedence::Lowest);
        let s = state(Extension::group([first, theme, second]));
        let actual = s.facet(&PAINT_LAYERS).unwrap();
        let expected: Vec<_> = bases
            .iter()
            .map(|b| PaintLayer::View(ViewPaint::Base(*b)))
            .chain([PaintLayer::View(ViewPaint::OneDark)])
            .collect();
        assert_eq!(*actual, expected);
    }
}

#[test]
fn basic_setup_includes_feature_bases_but_only_opening_find_installs_its_base() {
    use BasePaint::*;
    let before = state(codemirror_rs::utf16::setup::basic_setup());
    let bases = |s: &EditorState| {
        s.facet(&PAINT_LAYERS)
            .unwrap()
            .iter()
            .filter_map(|layer| match layer {
                PaintLayer::View(ViewPaint::Base(base)) => Some(*base),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        bases(&before),
        [Fold, Brackets, Tooltip, Completion, SelectionMatch]
    );
    let after = search::open_search_panel(&before, search::SearchPanelInput::Missing)
        .unwrap()
        .unwrap()
        .apply(&before)
        .unwrap()
        .state;
    assert_eq!(
        bases(&after),
        [Fold, Brackets, Tooltip, Completion, SelectionMatch, Find]
    );
}

fn config(name: &str) -> Extension {
    let [fold, find, marks, brackets, tip, complete] = features();
    let theme = one_dark_theme().with_precedence(Precedence::Lowest);
    match name {
        "themeFirst" => Extension::group([theme, fold, find, marks, brackets, tip, complete]),
        "stockFirst" => Extension::group([fold, find, marks, brackets, tip, complete, theme]),
        "split" => Extension::group([fold, marks, tip, theme, find, brackets, complete]),
        "completionFirst" => Extension::group([complete, theme, fold, marks, find, brackets, tip]),
        "normal" => {
            Extension::group([fold, find, marks, brackets, tip, complete, one_dark_theme()])
        }
        "host" => {
            let host = Extension::group(
                [
                    (
                        MatchPaintRole::SearchMatch,
                        0x163352ff,
                        Some(MatchOutline::Solid(Stroke {
                            width_px: 2,
                            color: Color::from_rgba32(0x789abcff),
                        })),
                    ),
                    (MatchPaintRole::SelectionMatch, 0x8b324aff, None),
                    (MatchPaintRole::FocusedMatchingBracket, 0x56814aff, None),
                ]
                .map(|(role, rgba, outline)| {
                    override_match_paint(
                        role,
                        MatchPaint {
                            background: Some(Color::from_rgba32(rgba)),
                            outline,
                        },
                    )
                }),
            )
            .with_precedence(Precedence::Lowest);
            Extension::group([host, theme, fold, find, marks, brackets, tip, complete])
        }
        "stockOnly" => Extension::group([fold, find, marks, brackets, tip, complete]),
        _ => panic!("unknown configuration {name}"),
    }
}

fn update(
    root: &mut HighlightPaintRoot<'static>,
    state: &mut EditorState,
    slot: &Compartment,
    name: &str,
) {
    let after = state
        .prepare_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(config(name))],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    update_highlight_root(root, state, &after);
    *state = after;
}

fn sample(root: Option<&HighlightPaintRoot<'_>>, s: &EditorState) -> String {
    let black = Color::from_rgba32(255);
    let (fold, find, selection, bracket, tooltip, arrow, row, disabled) = match root {
        Some(r) => (
            fold_placeholder_frame_in_root(r, s),
            search_match_paint_in_root(r, s, false),
            selection_match_paint_in_root(r, s, false),
            bracket_match_paint_in_root(r, s, true, true),
            tooltip_surface_colors_in_root(r, s, black),
            tooltip_style_in_root(r, s).arrow_before.bottom,
            completion_selection_colors_in_root(r, s, false),
            completion_selection_colors_in_root(r, s, true),
        ),
        None => (
            fold_placeholder_frame(s),
            search_match_paint(s, false),
            selection_match_paint(s, false),
            bracket_match_paint(s, true, true),
            tooltip_surface_colors(s, black),
            tooltip_style(s).arrow_before.bottom,
            completion_selection_colors(s, false),
            completion_selection_colors(s, true),
        ),
    };
    format!(
        "{:08x} {:08x} {} {} {}",
        fold.surface.background.rgba32(),
        fold.surface.foreground.rgba32(),
        fold.edges[0].map_or(0, |stroke| stroke.width_px),
        [
            find.background.unwrap(),
            selection.background.unwrap(),
            bracket.background.unwrap(),
            tooltip.background,
            tooltip.foreground,
            arrow,
            row.background,
            disabled.background
        ]
        .map(|c| format!("{:08x}", c.rgba32()))
        .join(" "),
        match find.outline {
            Some(MatchOutline::Solid(stroke)) =>
                format!("{}:{:08x}", stroke.width_px, stroke.color.rgba32()),
            _ => "-".into(),
        }
    )
}

#[test]
fn shared_root_and_local_queries_follow_pinned_stylesheets() {
    let mut root = HighlightPaintRoot::default();
    let slot = Compartment::new();
    let peer_slot = Compartment::new();
    let mut target = state(slot.of(config("themeFirst")));
    let mut peer = None;
    mount_highlight_root(&mut root, &target);
    let fixture = include_str!("fixtures/one_dark_unit_stock_root.txt");
    let initial = fixture.lines().next().unwrap().split_once(' ').unwrap().1;
    for line in fixture.lines() {
        let (step, expected) = line.split_once(' ').unwrap();
        match step {
            "opens" => (),
            "peer" => {
                let s = state(peer_slot.of(config("stockFirst")));
                mount_highlight_root(&mut root, &s);
                peer = Some(s);
            }
            "peer-split" => update(&mut root, peer.as_mut().unwrap(), &peer_slot, "split"),
            "peer-closes" => drop(peer.take().unwrap()),
            name => update(&mut root, &mut target, &slot, name),
        }
        assert_eq!(sample(Some(&root), &target), expected, "root: {step}");
        assert_eq!(
            sample(None, &target),
            if step.starts_with("peer") {
                initial
            } else {
                expected
            },
            "local: {step}"
        );
    }
}
