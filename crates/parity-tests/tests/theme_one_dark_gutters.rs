use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Transaction,
    theme_one_dark::{
        Color, GutterStyle, Stroke, SurfaceStyle, ViewColorProperty, ViewColorRole,
        dark_appearance, dark_appearance_enabled, gutter_style, one_dark_theme,
        override_view_color, view_color,
    },
    view::gutters::GutterSide,
};

fn rgba(hex: &str) -> Color {
    Color::from_rgba32(u32::from_str_radix(hex, 16).unwrap())
}

fn stroke(value: &str) -> Option<Stroke> {
    if value == "-" {
        return None;
    }
    let (width, hex) = value.split_once(':').unwrap();
    Some(Stroke {
        width_px: width.parse().unwrap(),
        color: rgba(hex),
    })
}

fn configure(step: &str) -> Extension {
    use ViewColorProperty::{Background, BorderLeft, BorderRight, Foreground};
    use ViewColorRole::{ActiveLineGutter, Gutter};

    let wrapper = || {
        Extension::group([
            override_view_color(Gutter, Foreground, rgba("123456ff")),
            override_view_color(Gutter, Background, rgba("abcdef80")),
            override_view_color(Gutter, BorderLeft, rgba("987654ff")),
            override_view_color(Gutter, BorderRight, rgba("654321ff")),
        ])
    };
    let active = || {
        Extension::group([
            override_view_color(ActiveLineGutter, Foreground, rgba("f6d7c8ff")),
            override_view_color(ActiveLineGutter, Background, rgba("00000000")),
        ])
    };
    match step {
        "light" | "light-rtl" | "removed" => Extension::default(),
        "dark" => dark_appearance(),
        "one-dark" => one_dark_theme(),
        "wrapper-light" => wrapper(),
        "wrapper-dark" => Extension::group([dark_appearance(), wrapper()]),
        "wrapper-first" => Extension::group([wrapper(), one_dark_theme()]),
        "theme-first" => Extension::group([one_dark_theme(), wrapper()]),
        "active-first" => Extension::group([active(), wrapper(), one_dark_theme()]),
        "active-lower" => Extension::group([wrapper(), one_dark_theme(), active()]),
        "theme-removed" => Extension::group([dark_appearance(), wrapper(), active()]),
        _ => panic!("unexpected step {step}"),
    }
}

#[test]
fn gutter_paint_matches_light_dark_and_overridden_chromium_gutters() {
    let slot = Compartment::new();
    let doc = "first line\nsecond line\nthird line";
    let mut state = EditorState::with_extensions(doc, slot.of(Extension::default())).unwrap();
    state
        .update(Transaction::default().with_selection(EditorSelection::single(11, 11)))
        .unwrap();
    let selection = state.selection().clone();
    let mut retained = None;
    let mut last_step = "";
    for row in include_str!("fixtures/one_dark_gutters_browser.tsv").lines() {
        let fields: Vec<_> = row.split('\t').collect();
        let [step, side, dark, fg, bg, active_fg, active_bg, left, right] = fields[..] else {
            panic!("unexpected row {row}");
        };
        let side = match side {
            "before" => GutterSide::Before,
            "after" => GutterSide::After,
            _ => panic!("unexpected side {side}"),
        };
        if step != last_step {
            state
                .update(Transaction::default().with_effects([slot.reconfigure(configure(step))]))
                .unwrap();
            last_step = step;
        }
        let expected = GutterStyle {
            surface: SurfaceStyle {
                foreground: rgba(fg),
                background: rgba(bg),
            },
            active_line: SurfaceStyle {
                foreground: rgba(active_fg),
                background: rgba(active_bg),
            },
            border_left: stroke(left),
            border_right: stroke(right),
        };
        assert_eq!(state.text().as_str(), doc);
        assert_eq!(state.selection(), &selection);
        assert_eq!(dark_appearance_enabled(&state), dark == "1", "{step}");
        assert_eq!(gutter_style(&state, side), expected, "{step} {side:?}");
        if step == "one-dark" {
            retained = Some((state.clone(), side, expected));
        }
    }
    let (one_dark, side, expected) = retained.unwrap();
    assert_eq!(gutter_style(&one_dark, side), expected);
    // The generic query still returns only declarations, not base colors or inheritance.
    for (state, role) in [
        (&state, ViewColorRole::Gutter),
        (&one_dark, ViewColorRole::ActiveLineGutter),
    ] {
        assert_eq!(view_color(state, role, ViewColorProperty::Foreground), None);
    }
}
