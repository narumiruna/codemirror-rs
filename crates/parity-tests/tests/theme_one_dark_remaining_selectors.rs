use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Transaction,
    language::HighlightPaintRoot,
    search,
    theme_one_dark::{
        Color, EditorSurfaceColors, MatchOutline, MatchPaint, MatchPaintRole, Stroke,
        ViewColorProperty::{self, *},
        ViewColorRole::{self, *},
        active_line_background, active_line_background_in_root, drop_cursor_color,
        drop_cursor_color_in_root, editor_surface_colors, editor_surface_colors_in_root,
        mount_highlight_root, one_dark_theme, override_editor_surface, override_match_paint,
        override_view_color, panel_style, panel_style_in_root, search_match_paint,
        search_match_paint_in_root, selection_paint, selection_paint_in_root,
        update_highlight_root,
    },
    view::{
        panels::PanelPlacement,
        selection_layers::{SelectionPlatform, draw_selection},
    },
};
use serde_json::{Value, json};

const DOC: &str = "one one\nlast line";
const ROLES: [(&str, ViewColorRole, ViewColorProperty, u32); 11] = [
    ("nativeCaret", Content, Caret, 0xb13c_ffff),
    ("cursor", Cursor, BorderLeft, 0x2345_67ff),
    ("drop", DropCursor, BorderLeft, 0x2345_67ff),
    ("selection", Selection, Background, 0x8643_42ff),
    (
        "focusedSelection",
        FocusedSelection,
        Background,
        0x1354_32ff,
    ),
    ("nativeSelection", NativeSelection, Background, 0x1657_77ff),
    ("top", Panel, Background, 0x2a13_37ff),
    ("top", Panel, Foreground, 0xaabb_ccff),
    ("top", TopPanel, BorderBottom, 0x9876_54ff),
    ("bottom", BottomPanel, BorderTop, 0xab43_21ff),
    ("activeLine", ActiveLine, Background, 0x2855_77ff),
];
const SURFACE: EditorSurfaceColors = EditorSurfaceColors {
    background: Some(Color::from_rgba32(0x1029_38ff)),
    foreground: Some(Color::from_rgba32(0xf2e2_b2ff)),
};

fn host() -> Extension {
    Extension::group(
        ROLES
            .map(|(_, role, property, rgba)| {
                override_view_color(role, property, Color::from_rgba32(rgba))
            })
            .into_iter()
            .chain([
                override_editor_surface(SURFACE),
                override_match_paint(
                    MatchPaintRole::SearchMatch,
                    MatchPaint {
                        outline: Some(MatchOutline::Solid(Stroke {
                            width_px: 1,
                            color: Color::from_rgba32(0x920a_11ff),
                        })),
                        ..MatchPaint::default()
                    },
                ),
            ]),
    )
}

fn open(root: &mut HighlightPaintRoot<'static>, style: Extension, drawn: bool) -> EditorState {
    let mut state = if drawn {
        EditorState::with_extensions(
            DOC,
            Extension::group([
                style,
                draw_selection(Default::default()),
                search::extension(Default::default()),
            ]),
        )
    } else {
        EditorState::with_extensions(DOC, style)
    }
    .unwrap();
    state
        .update(Transaction::default().with_selection(EditorSelection::single(0, 3)))
        .unwrap();
    mount_highlight_root(root, &state);
    state
}

fn reconfigure(
    root: &mut HighlightPaintRoot<'static>,
    state: &mut EditorState,
    slot: &Compartment,
    style: Extension,
) {
    let before = state.clone();
    state
        .update(Transaction::default().with_effects([slot.reconfigure(style)]))
        .unwrap();
    update_highlight_root(root, &before, state);
}

fn paint(
    root: Option<&HighlightPaintRoot<'_>>,
    state: &EditorState,
    native: &EditorState,
) -> Value {
    let select = |state, focused| {
        let platform = SelectionPlatform::Default;
        root.map_or_else(
            || selection_paint(state, focused, platform),
            |root| selection_paint_in_root(root, state, focused, platform),
        )
    };
    let blurred = select(state, false);
    let focused = select(state, true);
    let plain = select(native, true);
    let surface = root.map_or_else(
        || editor_surface_colors(state),
        |root| editor_surface_colors_in_root(root, state),
    );
    let color = Color::rgba32;
    let panel = |place| {
        let p = root.map_or_else(
            || panel_style(state, place),
            |root| panel_style_in_root(root, state, place),
        );
        let stroke = p.border.unwrap();
        json!([
            color(p.background),
            color(p.foreground),
            stroke.width_px,
            color(stroke.color)
        ])
    };
    let find = |selected| {
        let p = root.map_or_else(
            || search_match_paint(state, selected),
            |root| search_match_paint_in_root(root, state, selected),
        );
        let (width, stroke) = match p.outline {
            Some(MatchOutline::Solid(stroke)) => (Some(stroke.width_px), Some(color(stroke.color))),
            Some(MatchOutline::Hidden) => (None, None),
            None => panic!("Fixture expects an explicit outline"),
        };
        json!([p.background.map(color), width, stroke])
    };
    json!({
        "root": [surface.background.map(color), surface.foreground.map(color)],
        "nativeCaret": color(plain.native_caret),
        "nativeSelection": plain.native_selection.map(color),
        "cursor": focused.drawn_cursor.map(color),
        "drop": color(root.map_or_else(|| drop_cursor_color(state), |root| drop_cursor_color_in_root(root, state))),
        "selection": blurred.drawn_selection.map(color),
        "focusedSelection": focused.drawn_selection.map(color),
        "top": panel(PanelPlacement::Top), "bottom": panel(PanelPlacement::Bottom),
        "activeLine": color(root.map_or_else(|| active_line_background(state), |root| active_line_background_in_root(root, state))),
        "find": find(false), "selectedFind": find(true),
    })
}

fn css_value(value: &Value) -> Value {
    if value.is_null() {
        return Value::Null;
    }
    if let Some(list) = value.as_array() {
        return Value::Array(list.iter().map(css_value).collect());
    }
    let raw = value.as_str().unwrap();
    if let Some(width) = raw.strip_suffix("px") {
        return json!(width.parse::<u8>().unwrap());
    }
    let channels = raw.split_once('(').unwrap().1.strip_suffix(')').unwrap();
    let mut channels = channels.split(", ");
    let rgb = (0..3).fold(0, |rgb, _| {
        (rgb << 8) | channels.next().unwrap().parse::<u32>().unwrap()
    });
    let alpha = channels.next().map_or(1.0, |a| a.parse::<f64>().unwrap());
    json!((rgb << 8) | (alpha * 255.0).round() as u32)
}

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/one_dark_remaining_selectors_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn lossless_surface_carets_and_selection_follow_the_same_root_order() {
    use codemirror_rs::utf16::{
        EditorSelection, EditorState, Extension, TextInput, theme_one_dark as theme,
        view::selection_layers::draw_selection,
    };

    let host = Extension::group(
        ROLES
            .map(|(_, role, property, rgba)| {
                theme::override_view_color(role, property, Color::from_rgba32(rgba))
            })
            .into_iter()
            .chain([theme::override_editor_surface(SURFACE)]),
    );
    let one_dark = theme::one_dark_theme();
    let order = |host_first| {
        if host_first {
            Extension::group([host.clone(), one_dark.clone()])
        } else {
            Extension::group([one_dark.clone(), host.clone()])
        }
    };
    let make = |style, drawn| {
        EditorState::new_with_extensions(
            TextInput::Units(&[97, 0xd800, 0xd83d, 0xde00]),
            EditorSelection::single(1, 3),
            Extension::group([
                style,
                if drawn {
                    draw_selection(Default::default())
                } else {
                    Extension::default()
                },
            ]),
        )
        .unwrap()
    };
    for host_first in [true, false] {
        let mut root = HighlightPaintRoot::default();
        let native = make(order(host_first), false);
        let drawn = make(order(host_first), true);
        let local = theme::selection_paint(&drawn, true, SelectionPlatform::Default);
        theme::mount_highlight_root(&mut root, &native);
        theme::mount_highlight_root(&mut root, &drawn);
        for step in ["opens", "peer joins"] {
            if step == "peer joins" {
                let peer = make(order(!host_first), true);
                theme::mount_highlight_root(&mut root, &peer);
            }
            let row = fixture()
                .find(|row| row["hostFirst"] == host_first && row["step"] == step)
                .unwrap();
            let surface = theme::editor_surface_colors_in_root(&root, &drawn);
            let plain =
                theme::selection_paint_in_root(&root, &native, true, SelectionPlatform::Default);
            let focused =
                theme::selection_paint_in_root(&root, &drawn, true, SelectionPlatform::Default);
            let blurred =
                theme::selection_paint_in_root(&root, &drawn, false, SelectionPlatform::Default);
            let ios = theme::selection_paint_in_root(&root, &drawn, true, SelectionPlatform::Ios);
            let actual = json!({"root": [surface.background.map(Color::rgba32), surface.foreground.map(Color::rgba32)],
                "nativeCaret": plain.native_caret.rgba32(), "nativeSelection": plain.native_selection.map(Color::rgba32),
                "cursor": focused.drawn_cursor.map(Color::rgba32), "drop": theme::drop_cursor_color_in_root(&root, &drawn).rgba32(),
                "selection": blurred.drawn_selection.map(Color::rgba32), "focusedSelection": focused.drawn_selection.map(Color::rgba32)});
            for (key, value) in actual.as_object().unwrap() {
                assert_eq!(*value, css_value(&row[key]), "{host_first}: {step}: {key}");
            }
            assert_eq!(focused.native_caret.rgba32(), 0);
            assert_eq!(focused.native_selection.map(Color::rgba32), Some(0));
            assert_eq!(ios.native_selection, plain.native_selection);
            assert_eq!(
                theme::selection_paint(&drawn, true, SelectionPlatform::Default),
                local
            );
        }
        assert_eq!(drawn.text().to_units(), [97, 0xd800, 0xd83d, 0xde00]);
    }
}

#[test]
fn remaining_selectors_follow_pinned_shared_root_order() {
    let host = host();
    let theme = one_dark_theme();
    let mut rows = fixture();
    for host_first in [true, false] {
        let order = |host_first| {
            if host_first {
                Extension::group([host.clone(), theme.clone()])
            } else {
                Extension::group([theme.clone(), host.clone()])
            }
        };
        let mut root = HighlightPaintRoot::default();
        let slot = Compartment::new();
        let native_slot = Compartment::new();
        let mut a = open(&mut root, slot.of(order(host_first)), true);
        let mut native = open(&mut root, native_slot.of(order(host_first)), false);
        let local = paint(None, &a, &native);
        let mut check =
            |step: &str, root: &HighlightPaintRoot<'_>, a: &EditorState, native: &EditorState| {
                let row = rows.next().unwrap();
                assert_eq!(row["hostFirst"], host_first);
                assert_eq!(row["step"], step);
                for state in [a, native] {
                    assert_eq!(state.text().to_string(), DOC);
                    assert_eq!(state.selection(), &EditorSelection::single(0, 3));
                }
                let actual = paint(Some(root), a, native);
                for (key, value) in actual.as_object().unwrap() {
                    assert_eq!(*value, css_value(&row[key]), "{host_first}: {step}: {key}");
                }
                actual
            };

        assert_eq!(check("opens", &root, &a, &native), local);
        let mut other_root = HighlightPaintRoot::default();
        let _isolated = open(&mut other_root, order(!host_first), true);
        check("independent peer joins", &root, &a, &native);
        let b = open(&mut root, order(!host_first), true);
        check("peer joins", &root, &a, &native);
        drop(b);
        check("peer closes", &root, &a, &native);
        assert_eq!(paint(None, &a, &native), local);
        let c = open(&mut root, order(host_first), true);
        check("peer remounts", &root, &a, &native);
        drop(c);
        check("remounted peer closes", &root, &a, &native);
        for (step, styles) in [
            ("A reorders", order(!host_first)),
            ("theme removed", host.clone()),
            ("theme restored", order(host_first)),
        ] {
            reconfigure(&mut root, &mut a, &slot, styles.clone());
            reconfigure(&mut root, &mut native, &native_slot, styles);
            check(step, &root, &a, &native);
        }
        let hidden = override_match_paint(
            MatchPaintRole::SelectedSearchMatch,
            MatchPaint {
                outline: Some(MatchOutline::Hidden),
                ..MatchPaint::default()
            },
        );
        reconfigure(
            &mut root,
            &mut a,
            &slot,
            Extension::group([order(host_first), hidden]),
        );
        check("selected outline hidden", &root, &a, &native);
        let _peer = open(&mut root, order(!host_first), true);
        check(
            "peer joins with selected outline hidden",
            &root,
            &a,
            &native,
        );
    }
    assert!(rows.next().is_none());
}

#[test]
fn lossless_root_uses_the_same_declaration_order() {
    use codemirror_rs::utf16::{
        EditorSelection, EditorState, Extension, TextInput, theme_one_dark as theme,
    };

    let host = Extension::group(
        ROLES
            .map(|(_, role, property, rgba)| {
                theme::override_view_color(role, property, Color::from_rgba32(rgba))
            })
            .into_iter()
            .chain([theme::override_editor_surface(SURFACE)]),
    );
    let one_dark = theme::one_dark_theme();
    let units: Vec<u16> = DOC.encode_utf16().collect();
    let open = |styles| {
        EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 3),
            Extension::group(styles),
        )
        .unwrap()
    };
    let mut root = HighlightPaintRoot::default();
    let a = open([host.clone(), one_dark.clone()]);
    theme::mount_highlight_root(&mut root, &a);
    for row in fixture().take(4) {
        match row["step"].as_str().unwrap() {
            "opens" | "peer closes" => (),
            "peer joins" => {
                theme::mount_highlight_root(&mut root, &open([one_dark.clone(), host.clone()]))
            }
            "independent peer joins" => continue,
            _ => unreachable!(),
        }
        let rgba = |role, prop| theme::view_color_in_root(&root, &a, role, prop).map(Color::rgba32);
        assert_eq!(
            json!([rgba(Editor, Background), rgba(Editor, Foreground)]),
            css_value(&row["root"])
        );
        for (key, role, prop, _) in ROLES {
            let browser = match prop {
                Background if role == Panel => &row[key][0],
                Foreground => &row[key][1],
                BorderBottom | BorderTop => &row[key][3],
                _ => &row[key],
            };
            assert_eq!(
                json!(rgba(role, prop)),
                css_value(browser),
                "{}: {key}: {prop:?}",
                row["step"]
            );
        }
    }
}
