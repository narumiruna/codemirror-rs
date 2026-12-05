use codemirror_rs::{
    Compartment, EditorState, Extension, Transaction,
    language::{
        Color, HighlightLayer::Active, HighlightPaintRoot, HighlightProperties, HighlightRule,
        HighlightSelector, HighlightStyle, HighlightTag,
    },
    theme_one_dark as byte,
    utf16::{self as unit, theme_one_dark as unit_theme},
};
use serde_json::Value;

const DOC: &str = "const x = 0; // ";
const RULES: &[HighlightRule<'_>] = &[HighlightRule::new(
    &[HighlightSelector::new("keyword")],
    HighlightProperties::color(Color::from_rgba32(0x2468_acff)),
)];

fn rgb(color: Color) -> String {
    let [r, g, b, a] = color.rgba32().to_be_bytes();
    assert_eq!(a, 255);
    format!("rgb({r}, {g}, {b})")
}

fn compare(label: &str, actual: Vec<Vec<String>>) {
    let oracle: Vec<Vec<String>> = include_str!("fixtures/one_dark_remount_browser.jsonl")
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            ["a", "b"]
                .into_iter()
                .filter_map(|id| row[id]["color"].as_str().map(str::to_owned))
                .collect()
        })
        .collect();
    for (i, (native, browser)) in actual.iter().zip(&oracle).enumerate() {
        println!("{label} step {i}: native {native:?}, Chromium {browser:?}");
    }
    assert_eq!(actual, oracle, "{label}");
}

#[test]
fn native_utf8_shared_highlight_remount() {
    let mut root = HighlightPaintRoot::default();
    let stock = byte::one_dark_highlighting();
    let view = byte::one_dark_theme();
    let custom = byte::highlight_layer(Active(HighlightStyle::define(RULES)));
    let a_slot = Compartment::new();
    let a_original = || Extension::group([custom.clone(), stock.clone(), view.clone()]);
    let doc = format!("{DOC}x");
    let mut a = EditorState::with_extensions(&doc, a_slot.of(a_original())).unwrap();
    byte::mount_highlight_root(&mut root, &a);
    let paint = |root: &HighlightPaintRoot<'static>, state: &EditorState| {
        assert_eq!(state.text().as_str(), doc);
        assert!(byte::dark_appearance_enabled(state));
        let (layers, theme) = byte::highlight_configuration(state);
        rgb(root
            .highlighting_for(
                &layers,
                &[HighlightTag::new("definitionKeyword")],
                None,
                theme,
            )
            .foreground
            .unwrap())
    };
    let mut actual = vec![vec![paint(&root, &a)]];
    let b = EditorState::with_extensions(
        &doc,
        Extension::group([stock.clone(), custom.clone(), view.clone()]),
    )
    .unwrap();
    byte::mount_highlight_root(&mut root, &b);
    actual.push(vec![paint(&root, &a), paint(&root, &b)]);
    for list in [a_original(), Extension::group([view, custom, stock])] {
        let start = a.clone();
        a.update(Transaction::default().with_effects([a_slot.reconfigure(list)]))
            .unwrap();
        assert_eq!(a.selection(), start.selection());
        byte::update_highlight_root(&mut root, &start, &a);
        actual.push(vec![paint(&root, &a), paint(&root, &b)]);
    }
    drop(b);
    actual.push(vec![paint(&root, &a)]);
    compare("UTF-8", actual);
}

#[test]
fn native_utf16_shared_highlight_remount() {
    let mut root = HighlightPaintRoot::default();
    let stock = unit_theme::one_dark_highlighting();
    let view = unit_theme::one_dark_theme();
    let custom = unit_theme::highlight_layer(Active(HighlightStyle::define(RULES)));
    let a_slot = unit::Compartment::new();
    let a_original = || unit::Extension::group([custom.clone(), stock.clone(), view.clone()]);
    let doc: Vec<_> = format!("{DOC}x").encode_utf16().collect();
    let sel = unit::EditorSelection::single(0, 0);
    let state = |ext| {
        unit::EditorState::new_with_extensions(unit::TextInput::Units(&doc), sel.clone(), ext)
            .unwrap()
    };
    let mut a = unit::view::EditorView::new(state(a_slot.of(a_original())));
    unit_theme::mount_highlight_root(&mut root, a.state());
    let paint = |root: &HighlightPaintRoot<'static>, state: &unit::EditorState| {
        assert_eq!(state.text().to_units(), doc);
        assert_eq!(state.selection(), &sel);
        assert!(unit_theme::dark_appearance_enabled(state));
        let (layers, theme) = unit_theme::highlight_configuration(state);
        rgb(root
            .highlighting_for(
                &layers,
                &[HighlightTag::new("definitionKeyword")],
                None,
                theme,
            )
            .foreground
            .unwrap())
    };
    let mut actual = vec![vec![paint(&root, a.state())]];
    let b = state(unit::Extension::group([
        stock.clone(),
        custom.clone(),
        view.clone(),
    ]));
    unit_theme::mount_highlight_root(&mut root, &b);
    actual.push(vec![paint(&root, a.state()), paint(&root, &b)]);
    for list in [a_original(), unit::Extension::group([view, custom, stock])] {
        let report = a
            .dispatch(&[unit::TransactionSpec {
                effects: &[a_slot.reconfigure(list)],
                ..Default::default()
            }])
            .unwrap();
        unit_theme::update_highlight_root(&mut root, report.start_state(), report.state());
        actual.push(vec![paint(&root, a.state()), paint(&root, &b)]);
    }
    drop(b);
    actual.push(vec![paint(&root, a.state())]);
    compare("UTF-16", actual);
}
