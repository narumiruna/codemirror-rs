use codemirror_rs::{
    Compartment, EditorState, Extension, Transaction,
    merge::{Side, UNIFIED_DELETED_TEXT_RGBA, merge_change_style},
    theme_one_dark::{one_dark_highlighting, one_dark_theme},
    view::dark_appearance,
};
use serde_json::{Value, json};

#[test]
fn stock_merge_paint_reads_each_editors_dark_request() {
    let theme = Compartment::new();
    let request = Compartment::new();
    let create = || {
        EditorState::with_extensions(
            "keep",
            Extension::group([
                theme.of(Extension::default()),
                request.of(Extension::default()),
            ]),
        )
        .unwrap()
    };
    let (mut a, mut b, mut unified) = (create(), create(), create());
    let retained = a.clone();
    let reconfigure = |state: &mut EditorState, slot: &Compartment, extension| {
        state
            .update(Transaction::default().with_effects([slot.reconfigure(extension)]))
            .unwrap();
    };
    for line in include_str!("fixtures/merge_change_style_browser.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let step = row["step"].as_str().unwrap();
        match step {
            "light" => {}
            "syntax only" => {
                for state in [&mut a, &mut b, &mut unified] {
                    reconfigure(state, &theme, one_dark_highlighting());
                }
            }
            "theme on original and unified" => {
                for state in [&mut a, &mut unified] {
                    reconfigure(state, &theme, one_dark_theme());
                }
            }
            "dark request does not need a theme" => {
                for state in [&mut b, &mut unified] {
                    reconfigure(state, &request, dark_appearance());
                }
            }
            "remove One Dark" => {
                for state in [&mut a, &mut unified] {
                    reconfigure(state, &theme, Extension::default());
                }
            }
            "remove last dark request" => {
                for state in [&mut b, &mut unified] {
                    reconfigure(state, &request, Extension::default());
                }
            }
            _ => panic!("unrecognized step: {step}"),
        }
        let style = |editor, side| {
            let paint = merge_change_style(editor, side);
            json!([paint.gutter_rgba, paint.underline_rgba, paint.underline_px])
        };
        let widget = merge_change_style(&unified, Side::A);
        assert_eq!(
            json!([
                style(&a, Side::A),
                style(&b, Side::B),
                [widget.gutter_rgba, UNIFIED_DELETED_TEXT_RGBA]
            ]),
            row["paints"],
            "{step}",
        );
        assert_eq!(
            merge_change_style(&retained, Side::A).gutter_rgba,
            0xee4433ff
        );
    }
}
