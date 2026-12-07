use std::sync::Arc;

use codemirror_autocomplete::autocomplete::utf16::{CompletionSource, completion_sources_at};
use codemirror_languages::{
    language::{
        css::{
            CssTop, css_language,
            utf16::{
                CssPropertySnapshot, css_completion_source, css_completion_support,
                define_css_completion_source,
            },
        },
        less::{
            less_language,
            utf16::{less_completion_source, less_completion_support},
        },
        lezer::{LANGUAGE_DATA, LanguageFacet},
        sass::{
            SassDialect, SassTop, sass_language,
            utf16::{sass_completion_source, sass_completion_support},
        },
        yaml::frontmatter_language::utf16::{
            YamlUnitFrontmatterLanguage, yaml_frontmatter_syntax_utf16,
        },
    },
    language_data::{NativeLanguage, xml_language},
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{EditorSelection, EditorState, Extension, StateConfig, Text, TextInput},
};
use serde_json::{Value, json};

fn state(lines: &[Vec<u16>], extensions: impl Into<Extension>) -> EditorState {
    let lines: Vec<_> = lines.iter().map(Vec::as_slice).collect();
    let text = Text::from_lines(&lines).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default()
                .with_line_separator(&"|\r\n|".encode_utf16().collect::<Vec<_>>())
                .into(),
            extensions.into(),
        ]),
    )
    .unwrap()
}

fn stock_source(name: &str) -> &'static CompletionSource {
    match name {
        "css" => css_completion_source(),
        "less" => less_completion_source(),
        "sass" => sass_completion_source(),
        _ => panic!("unknown source {name}"),
    }
}

fn check_fixtures(dialect: &str) {
    let mut records = include_str!("fixtures/stylesheet_frontmatter_completion.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let metadata = records.next().unwrap();
    let samples: Vec<Vec<u16>> = serde_json::from_value(metadata["samples"].clone()).unwrap();
    let style_keys: Vec<Vec<u16>> = serde_json::from_value(metadata["styleKeys"].clone()).unwrap();
    let custom = define_css_completion_source(|context| {
        matches!(
            context.node.name(),
            "VariableName" | "SassVariableName" | "AtKeyword"
        )
    });
    for fixture in records.filter(|row| row["dialect"] == dialect) {
        for incremental in [false, true] {
            let name = fixture["name"].as_str().unwrap();
            let styles = fixture["top"] == "Styles";
            let sources = match fixture["facet"].as_str().unwrap() {
                "stock" => vec![],
                "replaced" => {
                    let facet = LanguageFacet::new(Some(
                        LanguageData::default().with("probe", "alternate"),
                    ));
                    vec![LANGUAGE_DATA.add(move |node| node.is_top().then(|| Some(facet.clone())))]
                }
                "cleared" => vec![LANGUAGE_DATA.add(|node| node.is_top().then_some(None))],
                _ => panic!("unknown facet"),
            };
            let (wrapper, support) = match dialect {
                "css" => {
                    let css = css_language()
                        .configure(styles.then_some(CssTop::Styles), None)
                        .with_node_props(&sources);
                    (
                        if incremental {
                            YamlUnitFrontmatterLanguage::with_css(css)
                        } else {
                            YamlUnitFrontmatterLanguage::new(move |input| css.parse_utf16(input))
                        },
                        css_completion_support(),
                    )
                }
                "less" => {
                    let less = less_language().with_node_props(&sources);
                    (
                        if incremental {
                            YamlUnitFrontmatterLanguage::with_less(less)
                        } else {
                            YamlUnitFrontmatterLanguage::new(move |input| less.parse_utf16(input))
                        },
                        less_completion_support(),
                    )
                }
                "sass" | "scss" => {
                    let mode = if dialect == "scss" {
                        SassDialect::Scss
                    } else {
                        SassDialect::Indented
                    };
                    let sass = sass_language(mode)
                        .configure(styles.then_some(SassTop::Styles), None)
                        .with_node_props(&sources);
                    (
                        if incremental {
                            YamlUnitFrontmatterLanguage::with_sass(sass)
                        } else {
                            YamlUnitFrontmatterLanguage::new(move |input| sass.parse_utf16(input))
                        },
                        sass_completion_support(),
                    )
                }
                _ => panic!("unknown dialect {dialect}"),
            };
            let lines: Vec<Vec<u16>> = serde_json::from_value(fixture["lines"].clone()).unwrap();
            let state = state(
                &lines,
                Extension::group([
                    wrapper.extension(),
                    support,
                    CssPropertySnapshot::from_style_keys(&style_keys).extension(),
                ]),
            );
            let source = match fixture["source"].as_str().unwrap() {
                "custom" => &custom,
                name => stock_source(name),
            };
            for query in fixture["queries"].as_array().unwrap() {
                let pos: usize = serde_json::from_value(query["pos"].clone()).unwrap();
                let registered = [
                    completion_sources_at(&state, pos).unwrap(),
                    state
                        .language_data_at::<CompletionSource>("autocomplete", pos, Assoc::After)
                        .unwrap(),
                ];
                for (actual, expected) in registered
                    .iter()
                    .zip(query["registered"].as_array().unwrap())
                {
                    let expected = expected.as_array().unwrap();
                    assert_eq!(
                        actual.len(),
                        expected.len(),
                        "{name} at {pos}: registered sources"
                    );
                    for (actual, kind) in actual.iter().zip(expected) {
                        assert!(
                            Arc::ptr_eq(actual, stock_source(kind.as_str().unwrap())),
                            "{name} at {pos}: source identity"
                        );
                    }
                }
                for (explicit, expected) in [false, true]
                    .into_iter()
                    .zip(query["results"].as_array().unwrap())
                {
                    let actual = source(&state, pos, explicit).unwrap().map(|result| {
                    assert_eq!(result.to, None);
                    assert!(result.filter);
                    let again = source(&state, pos, explicit).unwrap().unwrap();
                    let options: Vec<_> = result.options.iter().map(|option| json!([
                        option.label,
                        String::from_utf16(option.kind.as_ref().unwrap()).unwrap(),
                        option.insert,
                    ])).collect();
                    let valid_for = result.valid_for.unwrap();
                    let valid: Vec<_> = samples.iter().map(|sample| valid_for(sample, 0..sample.len(), &state)).collect();
                    json!({"from": result.from, "options": options, "valid": valid, "shared": Arc::ptr_eq(&result.options, &again.options)})
                });
                    assert_eq!(
                        &actual.unwrap_or(Value::Null),
                        expected,
                        "{name} at {pos} (explicit={explicit})"
                    );
                }
            }
        }
    }
}

#[test]
fn direct_css_bodies() {
    check_fixtures("css");
}

#[test]
fn direct_less_bodies() {
    check_fixtures("less");
}

#[test]
fn direct_scss_bodies() {
    check_fixtures("scss");
}

#[test]
fn direct_indented_sass_body() {
    check_fixtures("sass");
}

#[test]
fn copied_css_root_metadata_does_not_make_xml_a_stylesheet() {
    let css = css_language().parse_utf16(&[]).unwrap();
    let rows = css.configured_node_types().unwrap().clone();
    // XML and CSS both use root term 6. Copy CSS's language ID and its rows,
    // which include its stock facet. The underlying grammar is still XML.
    let wrapper = YamlUnitFrontmatterLanguage::new(move |input| {
        xml_language()
            .parse_utf16(input)
            .map(|tree| tree.with_node_types(NativeLanguage::Css, rows.clone()))
    });
    let lines: Vec<Vec<u16>> = ["---", "title: example", "---", "<doc/>"]
        .map(|line| line.encode_utf16().collect())
        .into();
    let state = state(
        &lines,
        Extension::group([wrapper.extension(), css_completion_support()]),
    );
    let syntax = yaml_frontmatter_syntax_utf16(&state).unwrap().unwrap();
    let body = syntax.body.as_ref().unwrap();
    assert_eq!(body.tree.root().term(), CssTop::Sheet.term());
    assert!(body.data_facet() == Some(css_language().data_facet()));
    let pos = body.range.start + 2;
    assert_eq!(completion_sources_at(&state, pos).unwrap().len(), 1);
    let custom = define_css_completion_source(|_| panic!("unrelated syntax reached the predicate"));
    assert!(custom(&state, pos, true).unwrap().is_none());
}
