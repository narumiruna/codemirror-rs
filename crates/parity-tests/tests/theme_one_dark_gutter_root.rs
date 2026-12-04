use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Transaction,
    language::HighlightPaintRoot,
    theme_one_dark::{
        Color, ViewColorProperty::*, ViewColorRole::*, dark_appearance, gutter_style,
        gutter_style_in_root, mount_highlight_root, one_dark_theme, override_view_color,
        update_highlight_root, view_color,
    },
    view::gutters::{
        GutterConfig, GutterSide, gutter, gutter_slots, highlight_active_line_gutter, line_numbers,
    },
};
use serde_json::{Value, json};

const DOC: &str = "first\nsecond\nthird";
const HOST_FILL: Color = Color::from_rgba32(0x2468_acff);

fn open(root: &mut HighlightPaintRoot<'static>, styles: Extension) -> EditorState {
    let mut state = EditorState::with_extensions(
        DOC,
        Extension::group([
            line_numbers(Default::default()),
            gutter(GutterConfig {
                side: GutterSide::After,
                render_empty_elements: true,
                ..Default::default()
            }),
            highlight_active_line_gutter(),
            styles,
        ]),
    )
    .unwrap();
    state
        .update(Transaction::default().with_selection(EditorSelection::single(6, 6)))
        .unwrap();
    mount_highlight_root(root, &state);
    state
}

fn paint(root: &HighlightPaintRoot<'_>, state: &EditorState) -> Value {
    assert_eq!(state.text().as_str(), DOC);
    assert_eq!(state.selection(), &EditorSelection::single(6, 6));
    let slots = gutter_slots(state, 1..=3).unwrap();
    assert_eq!(slots.len(), 2);
    let sides = [GutterSide::Before, GutterSide::After];
    json!(sides.map(|side| {
        let slot = slots.iter().find(|slot| slot.side == side).unwrap();
        assert_eq!(slot.rows.len(), 3);
        for (index, row) in slot.rows.iter().enumerate() {
            assert_eq!(row.line_number, index + 1);
            assert_eq!(
                row.markers
                    .iter()
                    .any(|m| m.element_class == "cm-activeLineGutter"),
                index == 1
            );
            if side == GutterSide::Before {
                let number = row.line_number.to_string();
                assert!(
                    row.markers
                        .iter()
                        .any(|m| m.content.as_deref() == Some(&number))
                );
            }
        }
        let style = gutter_style_in_root(root, state, side);
        json!([
            style.surface.background.rgba32(),
            style.surface.foreground.rgba32(),
            style.active_line.background.rgba32(),
            style.active_line.foreground.rgba32(),
            style.border_left.map(|s| (s.width_px, s.color.rgba32())),
            style.border_right.map(|s| (s.width_px, s.color.rgba32())),
        ])
    }))
}

#[test]
fn active_gutter_fill_follows_shared_root_order() {
    let theme = one_dark_theme();
    let host = override_view_color(ActiveLineGutter, Background, HOST_FILL);
    let host_first = Extension::group([host.clone(), theme.clone()]);
    let theme_first = Extension::group([theme.clone(), host]);
    let custom = Extension::group([
        override_view_color(Gutter, Background, Color::from_rgba32(0xabcd_ef80)),
        override_view_color(Gutter, Foreground, Color::from_rgba32(0x1234_56ff)),
        override_view_color(Gutter, BorderLeft, Color::from_rgba32(0x9876_54ff)),
        override_view_color(Gutter, BorderRight, Color::from_rgba32(0x6543_21ff)),
        override_view_color(
            ActiveLineGutter,
            Foreground,
            Color::from_rgba32(0xf6d7_c8ff),
        ),
        override_view_color(ActiveLineGutter, Background, Color::from_rgba32(0)),
    ]);
    let mut rows = include_str!("fixtures/one_dark_gutter_root_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    for (order, first, second) in [
        ("host first", &host_first, &theme_first),
        ("theme first", &theme_first, &host_first),
    ] {
        // Direction changes physical gutter placement in Chrome, not the
        // separator edge or the paint for a logical gutter side.
        for dir in ["ltr", "rtl"] {
            let mut check = |step: &str, a: Value, peer: Option<Value>| {
                let mut actual = json!({"order": order, "dir": dir, "step": step, "a": a});
                if let Some(peer) = peer {
                    actual["peer"] = peer;
                }
                assert_eq!(actual, rows.next().unwrap(), "{order}, {dir}: {step}");
            };
            let mut root = HighlightPaintRoot::default();
            let mut isolated = HighlightPaintRoot::default();
            let slot = Compartment::new();
            let mut a = open(&mut root, slot.of(first.clone()));
            let c = open(&mut isolated, first.clone());
            let local = gutter_style(&a, GutterSide::Before);
            check("opens", paint(&root, &a), None);
            let b = open(&mut root, second.clone());
            check("peer joins", paint(&root, &a), Some(paint(&root, &b)));
            assert_eq!(gutter_style(&a, GutterSide::Before), local);
            assert_eq!(
                view_color(&a, ActiveLineGutter, Background),
                Some(local.active_line.background)
            );
            drop(b);
            check("peer closes", paint(&root, &a), Some(paint(&isolated, &c)));
            let b = open(&mut root, first.clone());
            check("peer remounts", paint(&root, &a), Some(paint(&root, &b)));
            drop(b);
            check("remounted peer closes", paint(&root, &a), None);
            for (step, styles) in [
                ("A remounts", second.clone()),
                ("theme only", theme.clone()),
                ("light custom", custom.clone()),
                ("dark stock", dark_appearance()),
                ("light stock", Extension::default()),
            ] {
                let before = a.clone();
                a.update(Transaction::default().with_effects([slot.reconfigure(styles)]))
                    .unwrap();
                update_highlight_root(&mut root, &before, &a);
                check(step, paint(&root, &a), None);
            }
        }
    }
    assert!(rows.next().is_none());
}

#[test]
fn gutter_wrapper_and_separators_follow_shared_root_order() {
    let wrapper = |fill, text, left, right| {
        Extension::group(
            [
                (Background, fill),
                (Foreground, text),
                (BorderLeft, left),
                (BorderRight, right),
            ]
            .map(|(property, rgba)| {
                override_view_color(Gutter, property, Color::from_rgba32(rgba))
            }),
        )
    };
    let host = wrapper(0x1234_56ff, 0xf6d7_c8ff, 0x9876_54ff, 0x6543_21ff);
    let light_peer = wrapper(0xabcd_ef80, 0x3158_73ff, 0, 0xcc22_77ff);
    let row_text = override_view_color(
        ActiveLineGutter,
        Foreground,
        Color::from_rgba32(0xfedc_baff),
    );
    let mut rows = include_str!("fixtures/one_dark_gutter_wrapper_root_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    for (scenario, other) in [("one dark", one_dark_theme()), ("light edges", light_peer)] {
        for host_first in [true, false] {
            let host_order = Extension::group([host.clone(), other.clone()]);
            let other_order = Extension::group([other.clone(), host.clone()]);
            let (first, second) = if host_first {
                (host_order, other_order)
            } else {
                (other_order, host_order)
            };
            let mut root = HighlightPaintRoot::default();
            let mut isolated = HighlightPaintRoot::default();
            let slot = Compartment::new();
            let mut a = open(&mut root, slot.of(first.clone()));
            let separate = open(&mut isolated, first.clone());
            let mut check = |step, a, peer| {
                let mut actual =
                    json!({"scenario": scenario, "hostFirst": host_first, "step": step, "a": a});
                if let Some(peer) = peer {
                    actual["peer"] = peer;
                }
                assert_eq!(
                    actual,
                    rows.next().unwrap(),
                    "{scenario}, host first: {host_first}, {step}"
                );
            };
            let sides = [GutterSide::Before, GutterSide::After];
            let local = sides.map(|side| gutter_style(&a, side));
            check("opens", paint(&root, &a), None);
            let b = open(&mut root, second.clone());
            check("peer joins", paint(&root, &a), Some(paint(&root, &b)));
            assert_eq!(sides.map(|side| gutter_style(&a, side)), local);
            assert_eq!(
                view_color(&a, Gutter, Foreground),
                Some(local[0].surface.foreground)
            );
            drop(b);
            check(
                "peer closes",
                paint(&root, &a),
                Some(paint(&isolated, &separate)),
            );
            let b = open(&mut root, first);
            check("peer remounts", paint(&root, &a), Some(paint(&root, &b)));
            drop(b);
            check("remounted peer closes", paint(&root, &a), None);
            for (step, styles) in [
                ("A reorders", second.clone()),
                (
                    "explicit active text",
                    Extension::group([second, row_text.clone()]),
                ),
                ("host only", host.clone()),
                ("all themes removed", Extension::default()),
            ] {
                let before = a.clone();
                a.update(Transaction::default().with_effects([slot.reconfigure(styles)]))
                    .unwrap();
                update_highlight_root(&mut root, &before, &a);
                check(step, paint(&root, &a), None);
            }
        }
    }
    assert!(rows.next().is_none());
}

#[test]
fn lossless_active_gutter_declaration_uses_the_same_root_order() {
    use codemirror_rs::utf16::{
        EditorSelection, EditorState, Extension, TextInput, theme_one_dark as theme,
    };

    let host = theme::override_view_color(ActiveLineGutter, Background, HOST_FILL);
    let one_dark = theme::one_dark_theme();
    let units: Vec<_> = DOC.encode_utf16().collect();
    let open = |styles| {
        EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(6, 6),
            Extension::group(styles),
        )
        .unwrap()
    };
    let a = open([host.clone(), one_dark.clone()]);
    let b = open([one_dark, host]);
    let mut root = HighlightPaintRoot::default();
    theme::mount_highlight_root(&mut root, &a);
    let shared = |root: &HighlightPaintRoot<'_>| {
        theme::view_color_in_root(root, &a, ActiveLineGutter, Background)
    };
    assert_eq!(shared(&root), Some(HOST_FILL));
    theme::mount_highlight_root(&mut root, &b);
    assert_eq!(
        shared(&root),
        Some(theme::ONE_DARK_THEME.active_line_gutter)
    );
    assert_eq!(
        theme::view_color(&a, ActiveLineGutter, Background),
        Some(HOST_FILL)
    );
}
