use codemirror_state::{Compartment, EditorSelection, EditorState, Extension, Transaction};
use codemirror_theme_one_dark::{
    self as theme, Color, FocusedContentPaint, NativeSelectionTarget,
    ViewColorProperty::Background, ViewColorRole::NativeSelection,
};
use codemirror_view::selection_layers::{SelectionPlatform, draw_selection};

const DOC: &str = "one dark";

fn rows() -> impl Iterator<Item = (&'static str, [&'static str; 5], [Color; 3])> {
    let fixture = include_str!("fixtures/native_selection_scope.tsv");
    assert_eq!(fixture.lines().count(), 9);
    fixture.lines().map(|line| {
        let [
            step,
            content,
            line,
            inline,
            block,
            panel,
            system,
            control_fill,
            control_caret,
        ] = line
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .expect("step, five browser targets and focused control paint");
        let paint = [system, control_fill, control_caret]
            .map(|hex| Color::from_rgba32(u32::from_str_radix(hex, 16).unwrap()));
        (step, [content, line, inline, block, panel], paint)
    })
}

fn setup(step: &str) -> (&[&str], bool) {
    match step {
        "theme" => (&["theme"], false),
        "theme-drawn" => (&["theme"], true),
        "host-before-theme-drawn" => (&["host", "theme"], true),
        "theme-before-host-drawn" => (&["theme", "host"], true),
        "host-before-theme-native" => (&["host", "theme"], false),
        "clear-before-theme-drawn" => (&["clear", "theme"], true),
        "highlight-only" => (&["highlight"], false),
        "bare-drawn" => (&[], true),
        "bare" => (&[], false),
        _ => panic!("unknown step: {step}"),
    }
}

fn assert_scope(
    step: &str,
    browser: [&str; 5],
    paint: impl Fn(SelectionPlatform, NativeSelectionTarget) -> Option<Color>,
) {
    use NativeSelectionTarget::*;
    use SelectionPlatform::{Default, Ios};

    for (target, expected) in [
        ContentRoot,
        Line,
        Line,
        OtherContentDescendant,
        OutsideContent,
    ]
    .into_iter()
    .zip(browser)
    {
        let actual = paint(Default, target);
        let cssom = format!("{:08x}", actual.map_or(0, Color::rgba32));
        assert_eq!(cssom, expected, "{step}: {target:?}");
    }
    // CSSOM reports both an unset and an explicit transparent fill as zero.
    assert_eq!(paint(Default, ContentRoot), None, "{step}");
    assert_eq!(paint(Default, OutsideContent), None, "{step}");
    if setup(step).1 {
        assert_eq!(paint(Default, Line), Some(Color::from_rgba32(0)), "{step}");
    }
    let block = paint(Default, OtherContentDescendant);
    if step == "clear-before-theme-drawn" {
        assert_eq!(block, Some(Color::from_rgba32(0)));
    } else if matches!(step, "bare-drawn" | "bare" | "highlight-only") {
        assert_eq!(block, None, "{step}");
    }
    // The iOS branch keeps line paint when drawSelection is installed.
    assert_eq!(paint(Ios, Line), block, "{step}");
}

fn assert_focused_control(
    step: &str,
    [system_selection, fill, caret]: [Color; 3],
    paint: impl Fn(SelectionPlatform, Color) -> FocusedContentPaint,
) {
    let focused = paint(SelectionPlatform::Default, system_selection);
    let drawn = setup(step).1;
    let automatic_caret = Color::from_rgba32(0x1122_33ff);
    assert_eq!(focused.native_caret.is_none(), drawn, "{step}: caret reset");
    assert_eq!(
        focused.native_caret.unwrap_or(automatic_caret),
        caret,
        "{step}: focused caret"
    );
    assert_eq!(
        focused.native_selection.unwrap_or(Color::from_rgba32(0)),
        fill,
        "{step}: focused fill"
    );
    if drawn {
        assert_eq!(focused.native_selection, Some(system_selection));
        let ios = paint(SelectionPlatform::Ios, system_selection);
        assert_eq!(ios.native_caret, None);
    }
}

#[test]
fn native_selection_scope_matches_chromium() {
    let slot = Compartment::new();
    let selection = EditorSelection::single(0, 3);
    let mut state = EditorState::with_extensions(DOC, slot.of(Extension::default())).unwrap();
    state
        .update(Transaction::default().with_selection(selection.clone()))
        .unwrap();
    let draw = draw_selection(Default::default());
    let mut root = Default::default();
    theme::mount_highlight_root(&mut root, &state);
    for (step, browser, control) in rows() {
        let (layers, drawn) = setup(step);
        let layers = layers.iter().map(|layer| match *layer {
            "theme" => theme::one_dark_theme(),
            "highlight" => theme::one_dark_highlighting(),
            "host" => theme::override_view_color(
                NativeSelection,
                Background,
                Color::from_rgba32(0x1234_5680),
            ),
            "clear" => {
                theme::override_view_color(NativeSelection, Background, Color::from_rgba32(0))
            }
            _ => unreachable!(),
        });
        let extension = Extension::group(layers.chain(drawn.then(|| draw.clone())));
        let before = state.clone();
        state
            .update(Transaction::default().with_effects([slot.reconfigure(extension)]))
            .unwrap();
        theme::update_highlight_root(&mut root, &before, &state);
        assert_eq!(state.text().as_str(), DOC);
        assert_eq!(state.selection(), &selection);
        assert_scope(step, browser, |platform, target| {
            let local = theme::native_selection_background(&state, platform, target);
            assert_eq!(
                theme::native_selection_background_in_root(&root, &state, platform, target),
                local
            );
            if target == NativeSelectionTarget::Line {
                assert_eq!(
                    theme::selection_paint(&state, true, platform).native_selection,
                    local
                );
            }
            local
        });
        assert_focused_control(step, control, |platform, system| {
            let local = theme::focused_content_paint(&state, platform, system);
            assert_eq!(
                theme::focused_content_paint_in_root(&root, &state, platform, system),
                local
            );
            if platform == SelectionPlatform::Ios {
                assert_eq!(
                    local.native_selection,
                    theme::native_selection_background(
                        &state,
                        platform,
                        NativeSelectionTarget::OtherContentDescendant
                    )
                );
            }
            local
        });
    }
}

#[test]
fn lossless_native_selection_scope_matches_the_same_chromium_rules() {
    use codemirror_state::utf16::{
        Compartment, EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
    };
    use codemirror_theme_one_dark::theme_one_dark::utf16 as theme;
    use codemirror_view::view::utf16::selection_layers::draw_selection;

    let slot = Compartment::new();
    let selection = EditorSelection::single(0, 3);
    let units: Vec<_> = DOC.encode_utf16().collect();
    let mut state = EditorState::new_with_extensions(
        TextInput::Units(&units),
        selection.clone(),
        slot.of(Extension::default()),
    )
    .unwrap();
    let draw = draw_selection(Default::default());
    let mut root = Default::default();
    theme::mount_highlight_root(&mut root, &state);
    for (step, browser, control) in rows() {
        let (layers, drawn) = setup(step);
        let layers = layers.iter().map(|layer| match *layer {
            "theme" => theme::one_dark_theme(),
            "highlight" => theme::one_dark_highlighting(),
            "host" => theme::override_view_color(
                NativeSelection,
                Background,
                Color::from_rgba32(0x1234_5680),
            ),
            "clear" => {
                theme::override_view_color(NativeSelection, Background, Color::from_rgba32(0))
            }
            _ => unreachable!(),
        });
        let extension = Extension::group(layers.chain(drawn.then(|| draw.clone())));
        let next = state
            .prepare_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(extension)],
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        theme::update_highlight_root(&mut root, &state, &next);
        state = next;
        assert_eq!(state.text().to_units(), units);
        assert_eq!(state.selection(), &selection);
        assert_focused_control(step, control, |platform, system| {
            let local = theme::focused_content_paint(&state, platform, system);
            assert_eq!(
                theme::focused_content_paint_in_root(&root, &state, platform, system),
                local
            );
            if platform == SelectionPlatform::Ios {
                assert_eq!(
                    local.native_selection,
                    theme::native_selection_background(
                        &state,
                        platform,
                        NativeSelectionTarget::OtherContentDescendant
                    )
                );
            }
            local
        });
        assert_scope(step, browser, |platform, target| {
            let local = theme::native_selection_background(&state, platform, target);
            assert_eq!(
                theme::native_selection_background_in_root(&root, &state, platform, target),
                local
            );
            if target == NativeSelectionTarget::Line {
                assert_eq!(
                    theme::selection_paint(&state, true, platform).native_selection,
                    local
                );
            }
            local
        });
    }
}
