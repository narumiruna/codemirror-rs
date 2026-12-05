use codemirror_rs::{
    Compartment, EditorState, Extension, Precedence, Transaction,
    language::HighlightPaintRoot,
    lint::{Diagnostic, Severity, extension, plan_lint_navigation_hover, set_diagnostics},
    theme_one_dark::{
        Color,
        ViewColorProperty::{BorderRight, BorderTop},
        ViewColorRole::Tooltip,
        dark_appearance, mount_highlight_root, one_dark_highlighting, one_dark_theme,
        override_view_color, tooltip_frame, tooltip_frame_in_root, update_highlight_root,
    },
    view::tooltips::{HoverSession, TooltipId, get_tooltip},
};
use serde_json::{Value, json};

fn paint(root: &HighlightPaintRoot<'_>, state: &EditorState) -> Value {
    assert_eq!(state.text().as_str(), "abc");
    assert_eq!(state.selection().main().head(), 0);
    let sections = get_tooltip(state, TooltipId::HOVER_HOST)
        .unwrap()
        .sections
        .unwrap();
    assert_eq!(sections.len(), 1);
    assert_eq!((sections[0].pos, sections[0].end), (0, Some(2)));
    let frame = tooltip_frame_in_root(root, state);
    json!(
        [frame.top, frame.right, frame.bottom, frame.left].map(|edge| {
            edge.map(|stroke| {
                json!([
                    stroke.width_px,
                    "solid",
                    format!("{:08x}", stroke.color.rgba32())
                ])
            })
        })
    )
}

#[test]
fn diagnostics_hover_body_edges_follow_the_mounted_style_order() {
    let slot = Compartment::new();
    let lint = extension();
    let top = override_view_color(Tooltip, BorderTop, Color::from_rgba32(0x8b54_2eff))
        .with_precedence(Precedence::Lowest);
    let right = override_view_color(Tooltip, BorderRight, Color::from_rgba32(0x1040_8080));
    let open = |root: &mut HighlightPaintRoot<'static>, extensions: Extension| {
        let mut state = EditorState::with_extensions(
            "abc",
            Extension::group([extensions, slot.of(Extension::default())]),
        )
        .unwrap();
        state
            .update(set_diagnostics(vec![Diagnostic::new(
                0..2,
                Severity::Warning,
                "check",
            )]))
            .unwrap();
        let hover = plan_lint_navigation_hover(&state, &mut HoverSession::default(), 0..2)
            .unwrap()
            .unwrap();
        state.update(hover).unwrap();
        mount_highlight_root(root, &state);
        state
    };
    let mut rows = include_str!("fixtures/one_dark_lint_tooltip_frame_root.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let mut check = |step, actual| {
        let mut expected = rows.next().unwrap();
        assert_eq!(
            expected.as_object_mut().unwrap().remove("step"),
            Some(json!(step))
        );
        assert_eq!(actual, expected, "{step}");
    };

    let mut root = HighlightPaintRoot::default();
    let first = Extension::group([top.clone(), lint.clone(), right.clone()]);
    let mut a = open(&mut root, first.clone());
    let local = tooltip_frame(&a);
    check("open", json!({"a": paint(&root, &a)}));
    let b = open(&mut root, Extension::group([lint.clone(), top, right]));
    check(
        "peer joins",
        json!({"a": paint(&root, &a), "b": paint(&root, &b)}),
    );
    drop(b);
    check("peer closes", json!({"a": paint(&root, &a)}));
    assert_eq!(tooltip_frame(&a), local);

    let mut isolated = HighlightPaintRoot::default();
    let c = open(&mut isolated, first);
    let stock = open(&mut root, lint);
    check(
        "isolated and stock editors",
        json!({"a": paint(&root, &a), "c": paint(&isolated, &c), "stock": paint(&root, &stock)}),
    );
    drop(stock);

    for (step, extensions) in [
        ("dark appearance", dark_appearance()),
        ("One Dark", one_dark_theme()),
        ("highlight only", one_dark_highlighting()),
        ("removed", Extension::default()),
    ] {
        let before = a.clone();
        a.update(Transaction::default().with_effects([slot.reconfigure(extensions)]))
            .unwrap();
        update_highlight_root(&mut root, &before, &a);
        check(step, json!({"a": paint(&root, &a)}));
    }
    assert!(rows.next().is_none());
}
