use std::{ops::Range, sync::Arc};

use codemirror_autocomplete::autocomplete::utf16::completion_sources_at;
use codemirror_languages::{
    language::{
        css::css_language,
        html::{
            HtmlAttributeSpec, HtmlCompletionConfig, HtmlLanguage, HtmlOptions, HtmlUnitAttributes,
            auto_close_tag_input_utf16, html_language, html_syntax_utf16,
            utf16::{html_completion_source_with, html_completion_support},
        },
        javascript::{JavascriptOptions, javascript_language},
        lezer::{LANGUAGE_DATA, LanguageFacet, ParseError, SyntaxNode, unit_highlight_snapshot},
        markdown::{
            MarkdownConfig, MarkdownUnitSyntax, markdown_data_facet_utf16, markdown_syntax_utf16,
            markdown_utf16_extension, markdown_utf16_with_html_base,
        },
    },
    language_data::{JsonLanguage, json_language},
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionPlan,
    },
};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "fixtures/markdown_configured_html_utf16.jsonl"
    ))
    .unwrap()
}

fn doc(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn text(source: &str) -> Text {
    Text::from_units(&source.encode_utf16().collect::<Vec<_>>()).unwrap()
}

fn create(doc: &Text, extensions: Extension) -> Result<EditorState, EditError> {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        extensions,
    )
}

fn application_json(attrs: &HtmlUnitAttributes<'_>) -> bool {
    let key: Vec<_> = "type".encode_utf16().collect();
    attrs
        .get(key.as_slice())
        .is_some_and(|ty| ty.iter().copied().eq("application/json".encode_utf16()))
}

fn html_base(strict: bool, json: &JsonLanguage) -> HtmlLanguage {
    html_language()
        .configure(
            Some(HtmlOptions {
                self_closing_tags: true,
                ..HtmlOptions::default()
            }),
            Some(strict),
        )
        .with_stock_mounts()
        .with_json_script_mount(application_json, json.clone())
        .with_json_script_mount(application_json, json_language().clone())
}

fn install(base: &HtmlLanguage, support: Extension) -> Extension {
    markdown_utf16_with_html_base(MarkdownConfig::default(), base, support)
}

fn syntax(state: &EditorState) -> Arc<MarkdownUnitSyntax> {
    markdown_syntax_utf16(state).unwrap().unwrap()
}

fn has(node: SyntaxNode<'_>, name: &str) -> bool {
    node.name() == name || node.children().any(|child| has(child, name))
}

fn owner(name: &'static str) -> LanguageData {
    LanguageData::default().with("owner", name)
}

fn bounds(ranges: impl IntoIterator<Item = Range<usize>>) -> Vec<[usize; 2]> {
    ranges.into_iter().map(|r| [r.start, r.end]).collect()
}

#[test]
fn configured_overlays_match_the_verified_pins_on_original_units() {
    let fixture = fixture();
    let doc = doc(&fixture["lines"]);
    let html = html_language();
    let css = css_language();
    let js = javascript_language(JavascriptOptions::default());
    let json = json_language();
    let base = html_base(false, &json.configure(Some(true), None));
    let state = create(
        &doc,
        Extension::group([
            install(&base, Extension::default()),
            StateConfig::default().with_line_separator(&[13, 10]).into(),
            markdown_data_facet_utf16().of_utf16(owner("md")),
            html.utf16_data(owner("html")),
            css.utf16_data(owner("css")),
            js.utf16_data(owner("js")),
            json.utf16_data(owner("json")),
        ]),
    )
    .unwrap();
    assert_eq!(state.text(), &doc);
    assert!(html_syntax_utf16(&state).unwrap().is_none());
    let snapshot = syntax(&state);
    let overlays = snapshot.html_overlays().unwrap();
    let stock = create(&doc, markdown_utf16_extension()).unwrap();
    let stock = markdown_syntax_utf16(&stock).unwrap().unwrap();
    let stock_overlays = stock.html_overlays().unwrap();
    assert!(has(overlays[3].tree().root(), "SelfClosingTag"));
    assert!(has(overlays[4].tree().root(), "MismatchedCloseTag"));
    assert!(!has(stock_overlays[3].tree().root(), "SelfClosingTag"));
    assert!(!has(stock_overlays[4].tree().root(), "MismatchedCloseTag"));
    let outer = overlays
        .iter()
        .map(|html| {
            (
                html.host_kind().name(),
                bounds(html.included_ranges().iter().cloned()),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(json!(outer), fixture["overlays"]);
    let paint = unit_highlight_snapshot(&state).unwrap().unwrap();
    let mut mounts = Vec::new();
    for html in overlays {
        for mount in html.mounts() {
            let range = mount.range();
            assert_eq!(mount.text(), &doc.slice(range.clone()).unwrap());
            assert_eq!(mount.tree().root().range(), 0..range.len());
            let included = mount.included_ranges();
            assert!(included.windows(2).all(|w| w[0].end < w[1].start));
            assert!(paint.highlight_context(range.clone()).is_none());
            for part in included {
                assert_eq!(
                    paint.highlight_context(part.clone()),
                    mount.tree().highlight_context()
                );
            }
            mounts.push((
                mount.tree().root().name(),
                [range.start, range.end],
                bounds(included.iter().cloned()),
            ));
        }
    }
    assert_eq!(json!(mounts), fixture["mounts"]);
    for (name, regions) in [
        ("html", html.find_regions_utf16(&state)),
        ("css", css.find_regions_utf16(&state)),
        ("js", js.find_regions_utf16(&state)),
        ("json", json.find_regions_utf16(&state)),
    ] {
        assert_eq!(json!(bounds(regions.unwrap())), fixture["regions"][name]);
    }
    for probe in fixture["data"].as_array().unwrap() {
        let at: usize = serde_json::from_value(probe[0].clone()).unwrap();
        for (i, side) in [Assoc::Before, Assoc::After].into_iter().enumerate() {
            let owners = state.language_data_at::<&str>("owner", at, side).unwrap();
            assert_eq!(json!(owners), probe[i + 1], "at {at} {side:?}");
            assert_eq!(
                html.is_active_at_utf16(&state, at, side).unwrap(),
                owners == ["html"]
            );
            assert_eq!(
                json.is_active_at_utf16(&state, at, side).unwrap(),
                owners == ["json"]
            );
        }
    }

    let css_root = base.with_node_props(&[
        LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(css.data_facet().clone())))
    ]);
    let changed_root = create(&doc, install(&css_root, Extension::default())).unwrap();
    assert!(html.find_regions_utf16(&changed_root).unwrap().is_empty());
    assert_eq!(
        json!(bounds(css.find_regions_utf16(&changed_root).unwrap())),
        fixture["regions"]["html"]
    );
    assert_eq!(
        json!(bounds(json.find_regions_utf16(&changed_root).unwrap())),
        fixture["regions"]["json"]
    );

    let needle: Vec<_> = "[1]".encode_utf16().collect();
    let one = doc
        .to_units()
        .windows(needle.len())
        .position(|u| u == needle)
        .unwrap()
        + 1;
    let edit = ChangeSet::of(doc.len(), [Change::new(one..one + 1, text("20"))]).unwrap();
    let edited = state.update(&edit, None).unwrap().state;
    let new_snapshot = syntax(&edited);
    assert!(!Arc::ptr_eq(&snapshot, &new_snapshot));
    let json_regions = json.find_regions_utf16(&state).unwrap();
    let body = &json_regions[0];
    assert_eq!(
        json.find_regions_utf16(&edited).unwrap(),
        std::slice::from_ref(&(body.start..body.end + 1))
    );
    assert!(Arc::ptr_eq(&snapshot, &syntax(&state)));
    assert_eq!(state.text(), &doc);
}

fn switch(
    state: &EditorState,
    slot: &Compartment,
    ext: Extension,
) -> Result<EditorState, EditError> {
    let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), [])?);
    plan.effects.push(slot.reconfigure(ext));
    Ok(plan.apply(state)?.state)
}

#[test]
fn support_is_explicit_and_only_base_identity_replaces_unedited_syntax() {
    let base = html_base(false, json_language());
    let slot = Compartment::new();
    let doc = text("<div >x</div>\n\nprose <sp");
    let state = create(&doc, slot.of(install(&base, Extension::default()))).unwrap();
    let initial = syntax(&state);
    assert!(completion_sources_at(&state, 5).unwrap().is_empty());
    let source = html_completion_source_with(HtmlCompletionConfig {
        extra_global_attributes: &[HtmlAttributeSpec {
            name: "data-local",
            values: None,
        }],
        ..Default::default()
    });
    let state = switch(
        &state,
        &slot,
        install(&base.clone(), html_completion_support(source.clone())),
    )
    .unwrap();
    assert!(Arc::ptr_eq(&initial, &syntax(&state)));
    let sources = completion_sources_at(&state, 5).unwrap();
    assert_eq!(sources.len(), 1);
    assert!(Arc::ptr_eq(&sources[0], &source));
    assert!(
        source(&state, 5, true)
            .unwrap()
            .unwrap()
            .options
            .iter()
            .any(|item| item.label == text("data-local").to_units())
    );
    let prose = completion_sources_at(&state, doc.len()).unwrap();
    assert_eq!(prose.len(), 1);
    assert!(!Arc::ptr_eq(&prose[0], &source));

    let alternate = LanguageFacet::with_utf16_default(None, Some(owner("alternate")));
    for (facet, expected) in [(Some(alternate), vec!["alternate"]), (None, vec![])] {
        let configured = base
            .with_node_props(&[LANGUAGE_DATA.add(move |row| row.is_top().then(|| facet.clone()))]);
        let next = switch(
            &state,
            &slot,
            install(&configured, html_language().utf16_data(owner("html"))),
        )
        .unwrap();
        assert!(!Arc::ptr_eq(&initial, &syntax(&next)));
        assert!(
            !html_language()
                .is_active_at_utf16(&next, 5, Assoc::Before)
                .unwrap()
        );
        assert!(
            html_language()
                .find_regions_utf16(&next)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            next.language_data_at::<&str>("owner", 5, Assoc::Before)
                .unwrap(),
            expected
        );
    }
    assert!(Arc::ptr_eq(&initial, &syntax(&state)));

    for (support, expected) in [
        (Extension::default(), "<p>"),
        (auto_close_tag_input_utf16(), "<p></p>"),
    ] {
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text("<p")),
            EditorSelection::single(2, 2),
            install(&base, support),
        )
        .unwrap();
        let mut view = EditorView::new(state);
        view.apply_input(2..2, &text(">"), None).unwrap().unwrap();
        assert_eq!(view.state().text(), &text(expected));
    }
}

fn strict_offset(error: EditError) -> usize {
    match error {
        EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset, .. },
        )) => offset,
        _ => panic!("expected strict syntax rejection: {error:?}"),
    }
}

#[test]
fn strict_base_and_nested_json_errors_reject_atomically() {
    let fixture = fixture();
    let failures = fixture["failures"].as_array().unwrap();
    for (base, failure) in [
        (html_base(true, json_language()), &failures[0]),
        (
            html_base(false, &json_language().configure(Some(true), None)),
            &failures[1],
        ),
    ] {
        let invalid = doc(&failure["lines"]);
        let expected: usize = serde_json::from_value(failure["offset"].clone()).unwrap();
        let extension = install(&base, Extension::default());
        assert_eq!(
            strict_offset(create(&invalid, extension.clone()).err().unwrap()),
            expected
        );
        let state = create(&text("prose"), extension.clone()).unwrap();
        let original = syntax(&state);
        let change = ChangeSet::of(
            state.text().len(),
            [Change::new(0..state.text().len(), invalid.clone())],
        )
        .unwrap();
        assert_eq!(
            strict_offset(state.update(&change, None).err().unwrap()),
            expected
        );
        assert!(Arc::ptr_eq(&original, &syntax(&state)));
        assert_eq!(state.text(), &text("prose"));

        let slot = Compartment::new();
        let stock = markdown_utf16_extension();
        let state = create(
            &invalid,
            slot.of(Extension::group([stock, extension.clone()])),
        )
        .unwrap();
        let original = syntax(&state);
        assert_eq!(
            strict_offset(switch(&state, &slot, extension).err().unwrap()),
            expected
        );
        assert!(Arc::ptr_eq(&original, &syntax(&state)));
        assert_eq!(state.text(), &invalid);
    }
}
