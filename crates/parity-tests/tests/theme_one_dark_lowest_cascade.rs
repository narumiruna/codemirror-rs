//! Computed Chromium paint versus native role queries, using pinned npm archives.
use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Precedence, Transaction,
    autocomplete::completion_paint_extension,
    language::fold::{code_folding, fold_effect, fold_placeholder},
    search::{
        self, SearchPanelInput, highlight_search_matches, open_search_panel,
        selection_match_decorations, selection_match_extension,
    },
    theme_one_dark::{
        Color, MatchOutline, MatchPaint,
        MatchPaintRole::{SearchMatch, SelectedSearchMatch},
        SurfaceStyle,
        ViewColorProperty::{Background, BorderBottom, BorderTop, Foreground},
        ViewColorRole::{
            FoldPlaceholder, SelectedCompletion, Tooltip as TooltipRole, TooltipArrowAfter,
            TooltipArrowBefore,
        },
        active_line_background, completion_selection_colors, dark_appearance,
        dark_appearance_enabled, editor_surface_colors, fold_placeholder_frame, gutter_style,
        one_dark, one_dark_highlighting, one_dark_theme, override_match_paint, override_view_color,
        panel_style, search_match_paint, selection_match_paint, selection_paint, tooltip_style,
        tooltip_surface_colors,
    },
    view::{
        Viewport,
        gutters::GutterSide,
        panels::PanelPlacement,
        selection_layers::{SelectionPlatform, draw_selection},
        tooltips::{SHOW_TOOLTIP, Tooltip, active_tooltips},
    },
};
use serde_json::Value;

const DOC: &str = "one one one\nabc\na(1)";
const BLACK: Color = Color::from_rgba32(0x0000_00ff);

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/one_dark_lowest_cascade.jsonl")
        .lines()
        .skip(1) // package inventory, from the original audit
        .map(|line| serde_json::from_str(line).unwrap())
}

fn color(value: &Value) -> Color {
    let (_, components) = value.as_str().unwrap().split_once('(').unwrap();
    let mut parts = components.strip_suffix(')').unwrap().split(", ");
    let rgb = (0..3).fold(0, |rgb, _| {
        (rgb << 8) | parts.next().unwrap().parse::<u32>().unwrap()
    });
    let alpha = parts
        .next()
        .map_or(255, |v| (v.parse::<f64>().unwrap() * 255.).round() as u32);
    Color::from_rgba32((rgb << 8) | alpha)
}

fn width(value: &Value) -> u8 {
    value
        .as_str()
        .unwrap()
        .strip_suffix("px")
        .unwrap()
        .parse()
        .unwrap()
}

fn surface(actual: SurfaceStyle, expected: &Value, name: &str) {
    assert_eq!(actual.foreground, color(&expected["color"]), "{name}: text");
    assert_eq!(
        actual.background,
        color(&expected["backgroundColor"]),
        "{name}: fill"
    );
}

fn fold(state: &EditorState, expected: &Value, name: &str) {
    let frame = fold_placeholder_frame(state);
    surface(frame.surface, expected, name);
    assert_eq!(
        frame.edges[0].map_or(0, |edge| edge.width_px),
        width(&expected["borderTopWidth"]),
        "{name}"
    );
    if let Some(edge) = frame.edges[0]
        && !expected["borderTopColor"].is_null()
    {
        assert_eq!(edge.color, color(&expected["borderTopColor"]), "{name}");
    }
}

fn find(state: &EditorState, row: &Value, name: &str) {
    for (selected, key) in [(false, "find"), (true, "current")] {
        let expected = &row[key];
        let actual = search_match_paint(state, selected);
        assert_eq!(
            actual.background,
            Some(color(&expected["backgroundColor"])),
            "{name}: {key} fill"
        );
        if width(&expected["outlineWidth"]) == 1 {
            let Some(MatchOutline::Solid(stroke)) = actual.outline else {
                panic!("{name}: missing {key} outline");
            };
            assert_eq!(stroke.width_px, 1, "{name}: {key} outline width");
            assert_eq!(
                stroke.color,
                color(&expected["outlineColor"]),
                "{name}: {key} outline color"
            );
        } else {
            assert!(
                !matches!(actual.outline, Some(MatchOutline::Solid(_))),
                "{name}: extra {key} outline"
            );
        }
    }
}

fn install_stock() -> Extension {
    let mut tip = Tooltip::new(1);
    tip.arrow = true;
    Extension::group([
        code_folding(),
        search::extension(Default::default()),
        selection_match_extension(Default::default()),
        SHOW_TOOLTIP.of(Some(tip)),
        completion_paint_extension(),
        draw_selection(Default::default()),
    ])
}

fn configured(extensions: Extension) -> EditorState {
    let mut state = EditorState::with_extensions(DOC, extensions).unwrap();
    state
        .update(Transaction::default().with_selection(EditorSelection::single(0, 3)))
        .unwrap();
    state
}

#[test]
fn installed_stock_roles_compete_across_orders_and_reconfiguration() {
    let slot = Compartment::new();
    let stock = install_stock();
    let completion = completion_paint_extension();
    let theme = one_dark_theme();
    let low = theme.clone().with_precedence(Precedence::Lowest);
    let mut state = configured(slot.of(Extension::default()));
    let group = Extension::group;
    for row in rows().filter(|row| row["label"].is_string()) {
        let name = row["label"].as_str().unwrap();
        let ext = match name {
            "normal theme first" => group([theme.clone(), stock.clone()]),
            "normal stock first" => group([stock.clone(), theme.clone()]),
            "lowest stock first" => group([stock.clone(), low.clone()]),
            "lowest theme first" => group([low.clone(), stock.clone()]),
            "all lowest stock first" => {
                group([stock.clone(), theme.clone()]).with_precedence(Precedence::Lowest)
            }
            "all lowest theme first" => {
                group([theme.clone(), stock.clone()]).with_precedence(Precedence::Lowest)
            }
            "dark-only" => group([stock.clone(), dark_appearance()]),
            "highlight only" => group([stock.clone(), one_dark_highlighting()]),
            "combined" => group([stock.clone(), one_dark()]),
            "removed" => stock.clone(),
            "real completion normal" => group([completion.clone(), theme.clone()]),
            "real completion base wins" => group([completion.clone(), low.clone()]),
            "real completion theme wins" => group([low.clone(), completion.clone()]),
            "real completion removed" => completion.clone(),
            _ => panic!("unknown row {name}"),
        };
        state
            .update(Transaction::default().with_effects([slot.reconfigure(ext)]))
            .unwrap();
        assert_eq!(state.text().as_str(), DOC, "{name}");
        assert_eq!(state.selection(), &EditorSelection::single(0, 3), "{name}");
        assert_eq!(dark_appearance_enabled(&state), row["dark"], "{name}");
        let tooltip = tooltip_surface_colors(&state, BLACK);
        if name.starts_with("real completion") {
            surface(tooltip, &row["menu"], name);
            for (disabled, key) in [(false, "selected"), (true, "disabled")] {
                surface(
                    completion_selection_colors(&state, disabled),
                    &row[key],
                    name,
                );
            }
            continue;
        }

        state
            .update(Transaction::default().with_effects([fold_effect().of(13..15)]))
            .unwrap();
        if let Some(open) = open_search_panel(&state, SearchPanelInput::Missing) {
            state.update(open).unwrap();
        }
        let viewport = Viewport::complete(state.text());
        assert_eq!(
            highlight_search_matches(&state, &viewport)
                .unwrap()
                .iter(0)
                .count(),
            3,
            "{name}"
        );
        assert_eq!(
            selection_match_decorations(&state, &viewport)
                .unwrap()
                .iter(0)
                .count(),
            2,
            "{name}"
        );
        assert_eq!(active_tooltips(&state).len(), 1, "{name}");
        assert_eq!(
            fold_placeholder(&state, &(13..15)).unwrap().text.as_ref(),
            "…",
            "{name}"
        );
        fold(&state, &row["fold"], name);
        find(&state, &row, name);
        let inside = row["overlapTopology"]["findAncestor"].as_bool().unwrap();
        for (inside, key) in [
            (false, "standaloneSelectionMatch"),
            (inside, "selectionMatch"),
        ] {
            assert_eq!(
                selection_match_paint(&state, inside).background,
                Some(color(&row[key]["backgroundColor"])),
                "{name}: {key}"
            );
        }
        surface(tooltip, &row["tip"], name);
        let frame = tooltip_style(&state);
        assert_eq!(frame.background, tooltip.background, "{name}");
        assert_eq!(
            frame.border.map_or(0, |stroke| stroke.width_px),
            width(&row["tip"]["borderTopWidth"]),
            "{name}"
        );
        assert_eq!(
            frame.arrow_before.bottom,
            color(&row["arrowBefore"]["borderBottomColor"]),
            "{name}"
        );
        assert_eq!(
            frame.arrow_after.bottom,
            color(&row["arrowAfter"]["borderBottomColor"]),
            "{name}"
        );

        assert_eq!(
            editor_surface_colors(&state).foreground.unwrap_or(BLACK),
            color(&row["root"]["color"]),
            "{name}"
        );
        let drawn = selection_paint(&state, true, SelectionPlatform::Default);
        assert_eq!(
            drawn.drawn_selection,
            Some(color(&row["selection"]["backgroundColor"])),
            "{name}"
        );
        assert_eq!(
            drawn.native_caret,
            color(&row["caret"]["caretColor"]),
            "{name}"
        );
        assert_eq!(
            active_line_background(&state),
            color(&row["activeLine"]["backgroundColor"]),
            "{name}"
        );
        assert_eq!(
            gutter_style(&state, GutterSide::Before)
                .active_line
                .background,
            color(&row["activeGutter"]["backgroundColor"]),
            "{name}"
        );
        for (placement, key) in [
            (PanelPlacement::Top, "topPanel"),
            (PanelPlacement::Bottom, "bottomPanel"),
        ] {
            let panel = panel_style(&state, placement);
            surface(
                SurfaceStyle {
                    background: panel.background,
                    foreground: panel.foreground,
                },
                &row[key],
                name,
            );
        }
    }
}

#[test]
fn feature_installation_and_specific_host_properties() {
    let low = one_dark_theme().with_precedence(Precedence::Lowest);
    for row in rows().filter(|row| row["probe"].is_string() && row["probe"] != "lazy Find") {
        let name = row["probe"].as_str().unwrap();
        let feature = match name {
            "theme only" => Extension::default(),
            "selection only" => selection_match_extension(Default::default()),
            "find only" => search::extension(Default::default()),
            "idle tooltip" => SHOW_TOOLTIP.of(None),
            "idle completion" => completion_paint_extension(),
            "host overrides" => {
                let host = [
                    (TooltipRole, Foreground, 0xc123_45ff),
                    (FoldPlaceholder, BorderTop, 0xab12_34ff),
                    (TooltipArrowBefore, BorderTop, 0x3456_78ff),
                    (TooltipArrowAfter, BorderBottom, 0x7654_32ff),
                    (SelectedCompletion, Background, 0x4567_89ff),
                ]
                .map(|(role, property, value)| {
                    override_view_color(role, property, Color::from_rgba32(value))
                });
                let selected = override_match_paint(
                    SelectedSearchMatch,
                    MatchPaint {
                        background: Some(Color::from_rgba32(0x2456_78ff)),
                        outline: Some(MatchOutline::Hidden),
                    },
                )
                .with_precedence(Precedence::Lowest);
                Extension::group([install_stock(), Extension::group(host), selected])
            }
            _ => panic!("unknown row {name}"),
        };
        let state = configured(Extension::group([feature, low.clone()]));
        assert_eq!(dark_appearance_enabled(&state), row["dark"], "{name}");
        fold(&state, &row["fold"], name);
        find(&state, &row, name);
        assert_eq!(
            selection_match_paint(&state, false).background,
            Some(color(&row["match"]["backgroundColor"])),
            "{name}"
        );
        let frame = tooltip_style(&state);
        assert_eq!(
            frame.background,
            color(&row["menu"]["backgroundColor"]),
            "{name}"
        );
        for (side, before, after) in [
            ("above", frame.arrow_before.top, frame.arrow_after.top),
            ("below", frame.arrow_before.bottom, frame.arrow_after.bottom),
        ] {
            assert_eq!(before, color(&row[side][0]), "{name}: {side} before");
            assert_eq!(after, color(&row[side][1]), "{name}: {side} after");
        }
        for (disabled, key) in [(false, "active"), (true, "disabled")] {
            surface(
                completion_selection_colors(&state, disabled),
                &row[key],
                name,
            );
        }
        if matches!(name, "idle tooltip" | "idle completion" | "host overrides") {
            surface(tooltip_surface_colors(&state, BLACK), &row["menu"], name);
        }
    }
}

#[test]
fn lazy_find_installs_its_base_but_projections_keep_uninstalled_defaults() {
    let mut state = configured(dark_appearance());
    // The dark stock defaults are still usable by a host with no feature.
    let stock = rows().find(|row| row["label"] == "dark-only").unwrap();
    find(&state, &stock, "uninstalled Find fallback");
    fold(&state, &stock["fold"], "uninstalled fold fallback");
    surface(
        tooltip_surface_colors(&state, BLACK),
        &stock["tip"],
        "uninstalled tooltip fallback",
    );
    surface(
        completion_selection_colors(&state, true),
        &stock["disabled"],
        "uninstalled completion fallback",
    );

    let mut probe = rows().filter(|row| row["probe"] == "lazy Find");
    let initial = probe.next().unwrap();
    assert_eq!(
        color(&initial["find"]["backgroundColor"]),
        Color::from_rgba32(0)
    );
    let viewport = Viewport::complete(state.text());
    assert!(
        highlight_search_matches(&state, &viewport)
            .unwrap()
            .iter(0)
            .next()
            .is_none()
    );
    state
        .update(open_search_panel(&state, SearchPanelInput::Missing).unwrap())
        .unwrap();
    assert_eq!(
        highlight_search_matches(&state, &viewport)
            .unwrap()
            .iter(0)
            .count(),
        3
    );
    find(&state, &probe.next().unwrap(), "lazily installed Find");
    let later = override_match_paint(
        SearchMatch,
        MatchPaint {
            background: Some(Color::from_rgba32(0x9876_54ff)),
            outline: None,
        },
    )
    .with_precedence(Precedence::Lowest);
    state
        .update(Transaction::default().with_effects([later.append()]))
        .unwrap();
    find(
        &state,
        &probe.next().unwrap(),
        "lazily installed Find before a tied override",
    );
}
