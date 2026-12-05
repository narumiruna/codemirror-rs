use codemirror_rs::{
    Precedence,
    language::HighlightPaintRoot,
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
        theme_one_dark::{
            COLOR, Color, EditorSurfaceColors, ONE_DARK_THEME,
            ViewColorProperty::{Background, Foreground},
            ViewColorRole::{ActiveLine, BottomPanel, Editor, Panel, Tooltip, TopPanel},
            dark_appearance_enabled, editor_surface_colors, mount_highlight_root, one_dark_theme,
            override_editor_surface, override_view_color, update_highlight_root, view_color,
            view_color_in_root, view_style,
        },
        view::EditorView,
    },
};
use serde_json::{Value, json};

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/one_dark_utf16_colors.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn layers() -> [(&'static str, Extension); 6] {
    let rgb = |rgba| Color::from_rgba32(rgba);
    [
        ("theme", one_dark_theme()),
        (
            "host",
            Extension::group([
                override_editor_surface(EditorSurfaceColors {
                    foreground: Some(rgb(0x2468_acff)),
                    background: None,
                }),
                override_view_color(ActiveLine, Background, rgb(0x4466_8880)),
                override_view_color(Panel, Background, rgb(0x3245_43ff)),
                override_view_color(Tooltip, Background, rgb(0x6639_47ff)),
            ]),
        ),
        (
            "fill",
            override_editor_surface(EditorSurfaceColors {
                foreground: None,
                background: Some(rgb(0)),
            }),
        ),
        (
            "editor",
            override_view_color(Editor, Foreground, rgb(0xb9d8_80ff)),
        ),
        (
            "top",
            override_view_color(TopPanel, Background, rgb(0x3757_77ff)),
        ),
        (
            "peer",
            override_view_color(Tooltip, Foreground, rgb(0xeeee_66ff)),
        ),
    ]
}

fn group(layers: &[(&str, Extension)], names: &Value) -> Extension {
    Extension::group(names.as_array().unwrap().iter().map(|name| {
        let name = name.as_str().unwrap();
        let (label, prec) = name.split_once(':').unwrap_or((name, "default"));
        let precedence = match prec {
            "default" => Precedence::Default,
            "high" => Precedence::High,
            "low" => Precedence::Low,
            _ => panic!("unknown precedence {prec}"),
        };
        let (_, layer) = layers.iter().find(|(key, _)| *key == label).unwrap();
        layer.clone().with_precedence(precedence)
    }))
}

fn open(setup: &Value, slot: &Compartment, extension: Extension) -> EditorView {
    let units: Vec<u16> = serde_json::from_value(setup["units"].clone()).unwrap();
    let head = usize::try_from(setup["head"].as_u64().unwrap()).unwrap();
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(head, head),
            slot.of(extension),
        )
        .unwrap(),
    )
}

fn check_state(state: &EditorState, setup: &Value) {
    let head = usize::try_from(setup["head"].as_u64().unwrap()).unwrap();
    assert_eq!(json!(state.text().to_units()), setup["units"]);
    assert_eq!(state.selection(), &EditorSelection::single(head, head));
}

#[test]
fn lossless_surface_and_role_colors_replay_chromium_precedence() {
    let mut rows = fixture();
    let setup = rows.next().unwrap();
    let slot = Compartment::new();
    let mut view = open(&setup, &slot, Extension::default());
    let layers = layers();
    for row in rows.take_while(|row| row["applied"].is_array()) {
        let applied = &row["applied"];
        view.dispatch(&[TransactionSpec {
            effects: &[slot.reconfigure(group(&layers, applied))],
            ..TransactionSpec::default()
        }])
        .unwrap();
        let state = view.state();
        check_state(state, &setup);
        let dark = dark_appearance_enabled(state);
        assert_eq!(json!(dark), row["dark"], "{applied}");
        assert_eq!(view_style(state), dark.then_some(&ONE_DARK_THEME));
        let color = |role, property| view_color(state, role, property).map(Color::rgba32);
        let surface = editor_surface_colors(state);
        assert_eq!(
            surface.foreground.map(Color::rgba32),
            color(Editor, Foreground)
        );
        assert_eq!(
            surface.background.map(Color::rgba32),
            color(Editor, Background)
        );
        assert_eq!(
            json!([color(Editor, Foreground), color(Editor, Background)]),
            row["editor"],
            "{applied}"
        );
        assert_eq!(
            json!(color(ActiveLine, Background)),
            row["activeLine"],
            "{applied}"
        );
        assert_eq!(
            json!([color(BottomPanel, Background), color(TopPanel, Background)]),
            row["panels"],
            "{applied}"
        );
        assert_eq!(
            json!(color(Tooltip, Background)),
            row["tooltip"],
            "{applied}"
        );
    }
    view.dispatch(&[TransactionSpec {
        effects: &[slot.reconfigure(Extension::default())],
        ..TransactionSpec::default()
    }])
    .unwrap();
    let state = view.state();
    check_state(state, &setup);
    assert_eq!(editor_surface_colors(state), EditorSurfaceColors::default());
    assert_eq!(view_color(state, Tooltip, Background), None);
    assert_eq!(view_color(state, ActiveLine, Background), None);
}

#[test]
fn lossless_mounted_role_colors_replay_peer_order_and_remount() {
    let mut rows = fixture();
    let setup = rows.next().unwrap();
    let mut rows = rows.filter(|row| row["step"].is_string());
    let slot = Compartment::new();
    let layers = layers();
    let left = |names| group(&layers, &names);
    let mut a = open(&setup, &slot, left(json!(["host", "theme"])));
    let mut root = HighlightPaintRoot::default();
    mount_highlight_root(&mut root, a.state());
    let paint = |root: &HighlightPaintRoot<'_>, state: &EditorState| {
        check_state(state, &setup);
        assert_eq!(view_style(state), Some(&ONE_DARK_THEME));
        let color =
            |property| view_color_in_root(root, state, Tooltip, property).map(Color::rgba32);
        // The browser has a white stock tooltip fallback; the query only
        // returns typed declarations and must not pick up the peer's rule.
        json!([color(Background), color(Foreground).unwrap_or(0xffff_ffff)])
    };
    let mut step = |name| {
        let row = rows.next().unwrap();
        assert_eq!(row["step"], name);
        row
    };
    assert_eq!(paint(&root, a.state()), step("open")["a"]);
    let b = open(
        &setup,
        &Compartment::new(),
        left(json!(["theme", "host", "peer"])),
    );
    mount_highlight_root(&mut root, b.state());
    let join = step("join");
    assert_eq!(paint(&root, a.state()), join["a"]);
    assert_eq!(paint(&root, b.state()), join["b"]);
    assert_eq!(
        view_color(a.state(), Tooltip, Background),
        Some(Color::from_rgba32(0x6639_47ff))
    );
    assert_eq!(
        view_color_in_root(&root, a.state(), Tooltip, Foreground),
        None
    );
    assert_eq!(
        editor_surface_colors(b.state()).foreground,
        Some(COLOR.ivory)
    );
    drop(b);
    assert_eq!(paint(&root, a.state()), step("close")["a"]);
    for (names, expected_step) in [
        (json!(["host:high", "theme"]), Some("same order")),
        (json!(["theme", "host"]), None),
        (json!(["host", "theme"]), Some("remount")),
    ] {
        let update = a
            .dispatch(&[TransactionSpec {
                effects: &[slot.reconfigure(left(names))],
                ..TransactionSpec::default()
            }])
            .unwrap();
        update_highlight_root(&mut root, update.start_state(), update.state());
        if let Some(name) = expected_step {
            assert_eq!(paint(&root, a.state()), step(name)["a"], "{name}");
        }
    }
    assert!(rows.next().is_none());
}
