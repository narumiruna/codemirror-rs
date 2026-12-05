use std::{ops::Range, sync::Arc};

use codemirror_autocomplete::autocomplete::utf16::{CompletionSource, completion_sources_at};
use codemirror_languages::{
    language::{
        css::{
            css_language,
            utf16::{css_completion_source, css_completion_support},
        },
        html::{
            HtmlAttributeSpec, HtmlCompletionConfig, HtmlUnitAttributes, html_language,
            utf16::{html_completion_source_with, html_completion_support},
        },
        markdown::{
            MarkdownConfig, MarkdownDialect, MarkdownNodeKind, MarkdownUnitCodeParser,
            MarkdownUnitCodeResolver, MarkdownUnitConfig, MarkdownUnitNode,
            markdown_data_facet_utf16, markdown_syntax_utf16, markdown_utf16_configured,
        },
    },
    language_data::json_language,
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionPlan,
    },
};
use serde_json::{Value, json};

fn owner(name: &'static str) -> LanguageData {
    LanguageData::default().with("owner", name)
}

fn application_json(attrs: &HtmlUnitAttributes<'_>) -> bool {
    let key: Vec<_> = "type".encode_utf16().collect();
    attrs
        .get(key.as_slice())
        .is_some_and(|value| value.iter().copied().eq("application/json".encode_utf16()))
}

fn bounds(ranges: &[Range<usize>]) -> Vec<[usize; 2]> {
    ranges.iter().map(|r| [r.start, r.end]).collect()
}

fn collect_extended(node: MarkdownUnitNode<'_>, out: &mut Vec<(&'static str, usize, usize)>) {
    use MarkdownNodeKind::{Strikethrough, Table, Task};
    if matches!(node.kind(), Table | Task | Strikethrough) {
        let range = node.range();
        out.push((node.kind().name(), range.start, range.end));
    }
    for child in node.children() {
        collect_extended(child, out);
    }
}

#[test]
fn configured_extended_html_and_code_mounts_match_the_pinned_bundle() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/markdown_unit_configured.jsonl")).unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(fixture["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let html = html_language();
    let css = css_language();
    let json = json_language();
    let base = html
        .clone()
        .with_stock_mounts()
        .with_json_script_mount(application_json, json.clone());
    let html_source = html_completion_source_with(HtmlCompletionConfig {
        extra_global_attributes: &[HtmlAttributeSpec {
            name: "data-local",
            values: None,
        }],
        ..HtmlCompletionConfig::default()
    });
    let default_css: CompletionSource =
        Arc::new(|state, pos, explicit| css_completion_source()(state, pos, explicit));
    let css_support =
        css.utf16_data(LanguageData::default().with("autocomplete", default_css.clone()));
    let resolve: Arc<MarkdownUnitCodeResolver> = Arc::new(|word| {
        word.iter()
            .copied()
            .eq("json".encode_utf16())
            .then(|| MarkdownUnitCodeParser::Json(json_language().clone()))
    });
    let parser = MarkdownUnitConfig::new(MarkdownDialect::Extended)
        .with_html_base(
            &base,
            Extension::group([
                html_completion_support(html_source),
                css_completion_support(),
            ]),
        )
        .with_code_language_resolver(resolve, Some(MarkdownUnitCodeParser::Css(css.clone())));
    let slot = Compartment::new();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            slot.of(markdown_utf16_configured(
                MarkdownConfig::default(),
                parser.clone().with_default_code_support(css_support),
            )),
            markdown_data_facet_utf16().of_utf16(owner("md")),
            html.utf16_data(owner("html")),
            css.utf16_data(owner("css")),
            json.utf16_data(owner("json")),
        ]),
    )
    .unwrap();
    let snapshot = markdown_syntax_utf16(&state).unwrap().unwrap();
    let mut extended = Vec::new();
    collect_extended(snapshot.root(), &mut extended);
    assert_eq!(json!(extended), fixture["extended"]);

    let mut mounts = Vec::new();
    for overlay in snapshot.code_overlays() {
        mounts.push((
            overlay.host_kind().name(),
            overlay.tree().root().name(),
            bounds(overlay.included_ranges()),
        ));
    }
    for overlay in snapshot.html_overlays().unwrap() {
        mounts.push((
            overlay.host_kind().name(),
            overlay.tree().root().name(),
            bounds(overlay.included_ranges()),
        ));
    }
    mounts.sort_by_key(|row| row.2[0][0]);
    assert_eq!(json!(mounts), fixture["mounts"]);

    for row in fixture["owners"].as_array().unwrap() {
        let pos = row[0].as_u64().unwrap() as usize;
        let got = [Assoc::Before, Assoc::After]
            .map(|side| state.language_data_at::<&str>("owner", pos, side).unwrap());
        assert_eq!(json!(got), row[1], "owner at {pos}");
    }
    for row in fixture["queries"].as_array().unwrap() {
        let pos = row[0].as_u64().unwrap() as usize;
        let label: Vec<_> = row[1].as_str().unwrap().encode_utf16().collect();
        let sources = completion_sources_at(&state, pos).unwrap();
        let roles: Vec<_> = sources
            .iter()
            .map(|source| {
                if Arc::ptr_eq(source, &default_css) {
                    "default"
                } else if Arc::ptr_eq(source, css_completion_source()) {
                    "html-css"
                } else {
                    "other"
                }
            })
            .collect();
        assert_eq!(json!(roles), row[2], "source order at {pos}");
        let spans: Vec<_> = sources
            .iter()
            .map(|source| {
                let result = source(&state, pos, true).unwrap().unwrap();
                assert!(
                    result.options.iter().any(|item| item.label == label),
                    "label at {pos}"
                );
                [result.from, result.to.unwrap_or(pos)]
            })
            .collect();
        assert_eq!(json!(spans), row[3], "span at {pos}");
    }

    let mut toggle = TransactionPlan::new(ChangeSet::of(text.len(), []).unwrap());
    toggle
        .effects
        .push(slot.reconfigure(markdown_utf16_configured(MarkdownConfig::default(), parser)));
    let without_default_support = toggle.apply(&state).unwrap().state;
    assert!(Arc::ptr_eq(
        &snapshot,
        &markdown_syntax_utf16(&without_default_support)
            .unwrap()
            .unwrap()
    ));
    let css_at = fixture["queries"][0][0].as_u64().unwrap() as usize;
    let after = completion_sources_at(&without_default_support, css_at).unwrap();
    assert_eq!(after.len(), 1);
    assert!(Arc::ptr_eq(&after[0], css_completion_source()));
    assert_eq!(completion_sources_at(&state, css_at).unwrap().len(), 2);
}
