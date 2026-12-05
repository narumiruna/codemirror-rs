//! Replay pinned Chromium span paint with host-owned native roots.

use std::collections::BTreeMap;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, Transaction,
    language::{
        Color, HighlightContext,
        HighlightLayer::{Active, Fallback, Resolved},
        HighlightPaintRoot, HighlightProperties, HighlightResets, HighlightRule, HighlightSelector,
        HighlightStyle, HighlightTag, HighlightTheme, LanguageId, LanguageRootId,
    },
    theme_one_dark::{
        COLOR, ONE_DARK_HIGHLIGHT_STYLE, dark_appearance, highlight_configuration, highlight_layer,
        highlighting_for, mount_highlight_root, one_dark, one_dark_highlighting, one_dark_theme,
        update_highlight_root,
    },
};
use serde_json::{Value, json};

const DOC: &str = "const value = 1;";
const JAVASCRIPT: LanguageId = LanguageId::new("shared-root-test/javascript");
const CUSTOM: Color = Color::from_rgba32(0x2468_acff);
const KEYWORD: &[HighlightSelector<'_>] = &[HighlightSelector::new("keyword")];
const EMPTY: HighlightProperties = HighlightProperties::EMPTY;
static CUSTOM_RULES: [HighlightRule<'static>; 1] = [HighlightRule::new(
    KEYWORD,
    HighlightProperties {
        foreground: Some(CUSTOM),
        italic: true,
        ..EMPTY
    },
)];
static DARK_RULES: [HighlightRule<'static>; 1] = [HighlightRule::new(
    KEYWORD,
    HighlightProperties {
        foreground: Some(Color::from_rgba32(0x1357_9bff)),
        bold: true,
        ..EMPTY
    },
)
.with_resets(HighlightResets {
    normal_style: true,
    ..HighlightResets::NONE
})];
static SCOPED_RULES: [HighlightRule<'static>; 1] = [HighlightRule::new(
    KEYWORD,
    HighlightProperties::color(Color::from_rgba32(0x4173_52ff)),
)];
static BOLD_RULES: [HighlightRule<'static>; 1] = [HighlightRule::new(
    KEYWORD,
    HighlightProperties {
        bold: true,
        ..EMPTY
    },
)];

struct Editor {
    state: EditorState,
    slot: Compartment,
}

impl Editor {
    fn open(root: &mut HighlightPaintRoot<'static>, extensions: Extension) -> Self {
        let slot = Compartment::new();
        let state = EditorState::with_extensions(DOC, slot.of(extensions)).unwrap();
        mount_highlight_root(root, &state);
        Self { state, slot }
    }

    fn update(&mut self, root: &mut HighlightPaintRoot<'static>, transaction: Transaction) {
        let before = self.state.clone();
        self.state.update(transaction).unwrap();
        update_highlight_root(root, &before, &self.state);
    }

    fn set(&mut self, root: &mut HighlightPaintRoot<'static>, extensions: Extension) {
        self.update(
            root,
            Transaction::default().with_effects([self.slot.reconfigure(extensions)]),
        );
    }

    fn paint(&self, root: &HighlightPaintRoot<'_>) -> HighlightProperties {
        let (layers, theme) = highlight_configuration(&self.state);
        root.highlighting_for_context(
            &layers,
            &[HighlightTag::new("definitionKeyword")],
            Some(HighlightContext::new(JAVASCRIPT)),
            theme,
        )
    }
}

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/one_dark_shared_root_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn rgb(color: Option<Color>) -> Option<String> {
    color.map(|color| {
        let [r, g, b, a] = color.rgba32().to_be_bytes();
        assert_eq!(a, 255);
        format!("rgb({r}, {g}, {b})")
    })
}

fn check_witness(row: &Value, key: &str, editor: &Editor, root: &HighlightPaintRoot<'_>) {
    assert_eq!(editor.state.text().as_str(), DOC);
    let paint = editor.paint(root);
    let actual = json!({"color": rgb(paint.foreground), "italic": if paint.italic { "italic" } else { "normal" }});
    let expected = &row[key];
    assert_eq!(
        actual,
        json!({"color": expected["color"], "italic": expected["italic"]}),
        "{} editor {key}",
        row["step"],
    );
}

#[test]
fn replays_the_authoritative_shared_document_and_shadow_root_witness() {
    let mut main = HighlightPaintRoot::default();
    let mut shadow = HighlightPaintRoot::default();
    let custom = highlight_layer(Active(HighlightStyle::define(&CUSTOM_RULES)));
    let a_order = || Extension::group([custom.clone(), one_dark()]);
    let b_order = || Extension::group([one_dark(), custom.clone()]);
    let [alone, joined, closed, remounted, isolated] =
        rows().take(5).collect::<Vec<_>>().try_into().unwrap();

    let mut a = Editor::open(&mut main, a_order());
    let selection = a.state.selection().clone();
    assert_eq!(alone["step"], "a alone");
    check_witness(&alone, "a", &a, &main);

    let b = Editor::open(&mut main, b_order());
    assert_eq!(joined["step"], "b joins same Document");
    check_witness(&joined, "a", &a, &main);
    check_witness(&joined, "b", &b, &main);
    // The shared root changes paint, not A's document or installed layer order.
    let local = highlighting_for(&a.state, &[HighlightTag::new("keyword")], None);
    assert_eq!(local.foreground, Some(CUSTOM));
    assert_eq!(alone["a"]["classes"], joined["a"]["classes"]);

    drop(b);
    assert_eq!(closed["step"], "b destroyed without a update");
    check_witness(&closed, "a", &a, &main);
    a.set(&mut main, Extension::default());
    assert_eq!(a.paint(&main), EMPTY);
    a.set(&mut main, a_order());
    assert_eq!(remounted["step"], "a remounts");
    check_witness(&remounted, "a", &a, &main);

    let c = Editor::open(&mut shadow, b_order());
    assert_eq!(isolated["step"], "c joins in a ShadowRoot");
    check_witness(&isolated, "a", &a, &main);
    check_witness(&isolated, "c", &c, &shadow);
    assert_eq!(a.state.selection(), &selection);
}

#[test]
fn replays_module_order_and_editor_selection_controls() {
    let custom = HighlightStyle::define(&CUSTOM_RULES);
    let fresh_custom = HighlightStyle::define(&CUSTOM_RULES);
    assert_eq!(custom, fresh_custom);
    assert!(custom.shares_rule_storage_with(&fresh_custom));

    let dark = HighlightStyle::define(&DARK_RULES).with_theme(HighlightTheme::Dark);
    let scoped = HighlightStyle::define(&SCOPED_RULES).with_language_scope(JAVASCRIPT);
    let missed =
        HighlightStyle::define(&SCOPED_RULES).with_node_type_scope(LanguageRootId::fresh());
    let bold = HighlightStyle::define(&BOLD_RULES);
    let extensions = |labels: &Value| {
        Extension::group(labels.as_array().unwrap().iter().map(
            |name| match name.as_str().unwrap() {
                "combined" => one_dark(),
                "theme" => one_dark_theme(),
                "stock" => one_dark_highlighting(),
                "dark" => dark_appearance(),
                "custom" => highlight_layer(Active(custom)),
                "customFallback" => highlight_layer(Fallback(custom)),
                "freshCustom" => highlight_layer(Active(fresh_custom)),
                "darkOnly" => highlight_layer(Active(dark)),
                "darkFallback" => highlight_layer(Fallback(dark)),
                "scoped" => highlight_layer(Active(scoped)),
                "missed" => highlight_layer(Active(missed)),
                "missedFallback" => highlight_layer(Fallback(missed)),
                "bold" => highlight_layer(Active(bold)),
                name => panic!("unknown layer: {name}"),
            },
        ))
    };
    let mut roots = std::array::from_fn::<_, 3, _>(|_| HighlightPaintRoot::default());
    let mut editors = BTreeMap::new();
    let mut count = 0;
    for row in rows().skip(5) {
        let name = row["editor"].as_str().unwrap();
        let root = &mut roots[match name {
            "c" | "d" => 1,
            "e" | "f" => 2,
            _ => 0,
        }];
        match row["operation"].as_str().unwrap() {
            "open" => {
                assert!(
                    editors
                        .insert(
                            name.to_owned(),
                            Editor::open(root, extensions(&row["layers"]))
                        )
                        .is_none()
                );
            }
            "set" => editors
                .get_mut(name)
                .unwrap()
                .set(root, extensions(&row["layers"])),
            "edit" => {
                let end = DOC.len();
                let change = ChangeSet::single(Change::new(end..end, " ")).unwrap();
                let editor = editors.get_mut(name).unwrap();
                editor.update(root, Transaction::new(change));
                assert_eq!(editor.state.text().as_str(), format!("{DOC} "));
            }
            operation => panic!("unknown operation: {operation}"),
        }
        for (editor, expected) in row["paint"].as_object().unwrap() {
            let paint = editors[editor].paint(root);
            let actual =
                json!({"color": rgb(paint.foreground), "italic": paint.italic, "bold": paint.bold});
            assert_eq!(&actual, expected, "{} editor {editor}", row["step"]);
        }
        count += 1;
    }
    assert_eq!(count, 25);
}

#[test]
fn host_resolved_layers_are_local_overlays_and_never_remount_typed_modules() {
    let mut root = HighlightPaintRoot::default();
    let custom = HighlightStyle::define(&CUSTOM_RULES);
    let active = || highlight_layer(Active(custom));
    let mut a = Editor::open(&mut root, Extension::group([active(), one_dark()]));
    let b = Editor::open(&mut root, Extension::group([one_dark(), active()]));

    let host = HighlightProperties::color(CUSTOM);
    a.set(
        &mut root,
        Extension::group([active(), one_dark(), highlight_layer(Resolved(host))]),
    );
    assert_eq!(a.paint(&root).foreground, Some(CUSTOM));
    assert!(a.paint(&root).italic);
    assert_eq!(b.paint(&root).foreground, Some(COLOR.violet));

    let mut resolve_tag = |layers: &[_]| {
        root.mount(layers);
        root.highlighting_for(
            layers,
            &[HighlightTag::new("keyword")],
            None,
            HighlightTheme::Light,
        )
    };
    assert_eq!(resolve_tag(&[Fallback(custom), Resolved(EMPTY)]), EMPTY);
    assert_eq!(
        resolve_tag(&[Fallback(ONE_DARK_HIGHLIGHT_STYLE)]).foreground,
        Some(COLOR.violet)
    );
}
