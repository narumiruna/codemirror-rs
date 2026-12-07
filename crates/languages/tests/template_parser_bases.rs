use codemirror_languages::{
    language::{
        TemplateBaseOverlay, UnitMountParser,
        angular::{angular_syntax_utf16, angular_utf16_extension, angular_utf16_with_html_base},
        css::{css_language, utf16::css_completion_source},
        html::{HtmlLanguage, HtmlRawBody, HtmlUnitMount, html_language, html_syntax_utf16},
        javascript::{JavascriptTop, javascript_language, utf16::local_completion_source},
        jinja::{jinja_language, jinja_syntax_utf16},
        lezer::{ParseError, SyntaxNode, unit_highlight_snapshot},
        liquid::{liquid_language, liquid_syntax_utf16},
        php::{PhpTop, php_language, php_syntax_utf16},
        utf16::{IndentContext, IndentOptions, foldable, get_indentation},
        vue::{vue_syntax_utf16, vue_utf16_extension, vue_utf16_with_html_base},
    },
    language_data::{json_language, xml_language},
};
use codemirror_state::{
    ConfigurationError, EditError, LanguageData,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn states(doc: &[u16], extension: Extension) -> Result<EditorState, EditError> {
    EditorState::new_with_extensions(
        TextInput::Units(doc),
        EditorSelection::single(0, 0),
        extension,
    )
}

fn html_base() -> HtmlLanguage {
    let xml =
        UnitMountParser::new(|units, ranges| xml_language().parse_utf16_ranges(units, ranges));
    let attr: Vec<_> = "type".encode_utf16().collect();
    html_language()
        .with_stock_mounts()
        .with_tag_mount("block".encode_utf16().collect(), |_| true, xml.clone())
        .with_raw_body_mount(
            HtmlRawBody::Script,
            move |attrs| {
                attrs
                    .get(attr.as_slice())
                    .is_some_and(|&v| v == [u16::from(b'x')])
            },
            xml.clone(),
        )
        .with_attribute_mount("data-x".encode_utf16().collect(), None, xml)
}

fn attach_html(kind: &str, base: &HtmlLanguage) -> Extension {
    match kind {
        "html" => base.utf16_extension(),
        "angular" => angular_utf16_with_html_base(base, Extension::default()),
        "vue" => vue_utf16_with_html_base(base, Extension::default()),
        "php-html" => php_language().with_html_base(base).utf16_extension(),
        "jinja-html" => jinja_language().with_html_base(base).utf16_extension(),
        "liquid-html" => liquid_language().with_html_base(base).utf16_extension(),
        _ => unreachable!(),
    }
}

fn attach_json(kind: &str, strict: bool) -> Extension {
    let json = json_language().configure(Some(strict), None);
    let parser = UnitMountParser::new(move |units, ranges| json.parse_utf16_ranges(units, ranges));
    match kind {
        "jinja" => jinja_language().with_base_parser(parser).utf16_extension(),
        "liquid" => liquid_language().with_base_parser(parser).utf16_extension(),
        "php" | "php-program" => php_language()
            .configure((kind == "php-program").then_some(PhpTop::Program), None)
            .with_base_parser(parser)
            .utf16_extension(),
        _ => unreachable!(),
    }
}

fn nodes(root: SyntaxNode<'_>) -> Vec<Value> {
    let mut pending = vec![root];
    let mut result = Vec::new();
    while let Some(node) = pending.pop() {
        let range = node.range();
        result.push(json!([node.name(), range.start, range.end]));
        pending.extend(node.children().rev());
    }
    result
}

fn mounted_rows(kind: &str, state: &EditorState) -> Vec<Vec<Value>> {
    let children = |mounts: &[HtmlUnitMount]| {
        mounts
            .iter()
            .map(|m| nodes(m.tree().root_at(m.range().start).unwrap()))
            .collect()
    };
    let overlay = |base: &TemplateBaseOverlay| {
        if kind.ends_with("-html") {
            children(base.mounts())
        } else {
            vec![nodes(base.root())]
        }
    };
    match kind.split('-').next().unwrap() {
        "html" => children(html_syntax_utf16(state).unwrap().unwrap().mounts()),
        "angular" => children(
            angular_syntax_utf16(state)
                .unwrap()
                .unwrap()
                .host()
                .mounts(),
        ),
        "vue" => children(vue_syntax_utf16(state).unwrap().unwrap().host().mounts()),
        "php" => overlay(
            php_syntax_utf16(state)
                .unwrap()
                .unwrap()
                .base_overlay()
                .unwrap(),
        ),
        "jinja" => overlay(
            jinja_syntax_utf16(state)
                .unwrap()
                .unwrap()
                .base_overlay()
                .unwrap(),
        ),
        "liquid" => overlay(
            liquid_syntax_utf16(state)
                .unwrap()
                .unwrap()
                .base_overlay()
                .unwrap(),
        ),
        _ => unreachable!(),
    }
}

fn active(state: &EditorState) -> String {
    let mut result = String::new();
    for pos in 0..=state.text().len() {
        for side in [-1., 0., 1.] {
            let data = state
                .language_data_at_with_side::<bool>("probe", pos, side)
                .unwrap();
            result.push(if data.is_empty() { '0' } else { '1' });
        }
    }
    result
}

fn check_services(kind: &str, state: &EditorState, row: &Value) {
    let snapshot = unit_highlight_snapshot(state).unwrap().unwrap();
    let mut marks = vec![b'-'; state.text().len()];
    for span in snapshot.highlights(0..marks.len()).unwrap() {
        for (name, mark) in [
            ("tagName", b'T'),
            ("string", b'S'),
            ("attributeValue", b'A'),
        ] {
            if span
                .tags
                .iter()
                .any(|tag| tag.name() == name && tag.modifiers().is_empty())
            {
                marks[span.range.clone()].fill(mark);
                break;
            }
        }
    }
    assert_eq!(
        json!(String::from_utf8(marks).unwrap()),
        row["marks"],
        "{kind} highlights"
    );
    let ctx = IndentContext::new(state, IndentOptions::default()).unwrap();
    for line in row["lines"].as_array().unwrap() {
        let from = line[0].as_u64().unwrap() as usize;
        let to = line[1].as_u64().unwrap() as usize;
        assert_eq!(
            json!(foldable(state, from..to).map(|r| [r.start, r.end])),
            line[2],
            "{kind} fold at {from}"
        );
        assert_eq!(
            json!(get_indentation(&ctx, from).unwrap()),
            line[3],
            "{kind} indent at {from}"
        );
    }
    if let Some(c) = row["completion"].as_array() {
        let source = if kind == "jinja-js" {
            local_completion_source()
        } else {
            css_completion_source()
        };
        let result = source(state, c[0].as_u64().unwrap() as usize, true)
            .unwrap()
            .unwrap();
        assert_eq!(json!(result.from), c[1]);
        let labels: Vec<_> = result
            .options
            .iter()
            .filter_map(|o| String::from_utf16(&o.label).ok())
            .filter(|s| matches!(s.as_str(), "value" | "--theme"))
            .collect();
        assert_eq!(json!(labels), c[2]);
    }
}

fn replace_unit(state: &EditorState, pos: usize, unit: u8) -> ChangeSet {
    ChangeSet::of(
        state.text().len(),
        [Change::new(
            pos..pos + 1,
            Text::from_units(&[u16::from(unit)]).unwrap(),
        )],
    )
    .unwrap()
}

fn check_changes(
    kind: &str,
    state: &EditorState,
    slot: &Compartment,
    configured: Extension,
    c: &[Value],
) {
    let stock = match kind {
        "html" => html_language().with_stock_mounts().utf16_extension(),
        "angular" => angular_utf16_extension(),
        "vue" => vue_utf16_extension(),
        _ => unreachable!(),
    };
    let off = state
        .prepare_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(stock)],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert_eq!(json!(active(&off)), c[0], "{kind} reconfiguration");
    let change = replace_unit(&off, c[1].as_u64().unwrap() as usize, b'y');
    let edited = off
        .prepare_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(configured)],
            changes: Some(TransactionChanges::Prepared(&change)),
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert_eq!(json!(active(&edited)), c[2], "{kind} edit");
}

fn check_rejection<T>(result: Result<T, EditError>, expected: &Value) {
    let Err(EditError::Configuration(ConfigurationError::StrictSyntax(
        ParseError::UnexpectedToken { offset, .. },
    ))) = result
    else {
        panic!("expected strict failure at {expected}");
    };
    assert_eq!(json!(offset), *expected);
}

#[test]
fn configured_parser_routes_match_the_pin() {
    for line in include_str!("fixtures/template_parser_bases.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let kind = row["kind"].as_str().unwrap();
        let doc: Vec<u16> = serde_json::from_value(row["doc"].clone()).unwrap();
        let probe = LanguageData::default().with("probe", true);
        let js = javascript_language(Default::default());
        let css = css_language();
        let (parser, data) = match kind {
            "jinja-js" => (
                jinja_language()
                    .with_base_parser(UnitMountParser::new(move |u, r| {
                        js.parse_top_utf16_ranges(JavascriptTop::Script, u, r)
                    }))
                    .utf16_extension(),
                js.utf16_data(probe),
            ),
            "liquid-css" => (
                liquid_language()
                    .with_base_parser(UnitMountParser::new(move |u, r| {
                        css.parse_utf16_ranges(u, r)
                    }))
                    .utf16_extension(),
                css.utf16_data(probe),
            ),
            "php" | "php-program" | "jinja" | "liquid" => {
                (attach_json(kind, false), json_language().utf16_data(probe))
            }
            _ => (
                attach_html(kind, &html_base()),
                xml_language().utf16_data(probe),
            ),
        };
        let slot = Compartment::new();
        let state = states(&doc, Extension::group([slot.of(parser.clone()), data])).unwrap();
        assert_eq!(
            json!(mounted_rows(kind, &state)),
            row["mounts"],
            "{kind} tree"
        );
        let regions = match kind {
            "jinja-js" => js.find_regions_utf16(&state),
            "liquid-css" => css.find_regions_utf16(&state),
            "jinja" | "liquid" | "php" | "php-program" => {
                json_language().find_regions_utf16(&state)
            }
            _ => xml_language().find_regions_utf16(&state),
        }
        .unwrap();
        assert_eq!(
            json!(
                regions
                    .into_iter()
                    .map(|r| [r.start, r.end])
                    .collect::<Vec<_>>()
            ),
            row["regions"],
            "{kind} regions"
        );
        check_services(kind, &state, &row);
        if let Some(c) = row["changes"].as_array() {
            check_changes(kind, &state, &slot, parser, c);
        }
        assert_eq!(json!(active(&state)), row["active"], "{kind} retained data");
        if let Some(c) = row["strict"].as_array() {
            let units: Vec<u16> = serde_json::from_value(c[0].clone()).unwrap();
            let valid = states(&units, attach_json(kind, true)).unwrap();
            let change = replace_unit(&valid, c[1].as_u64().unwrap() as usize, b'!');
            check_rejection(valid.update(&change, None), &c[2]);
            assert_eq!(valid.text().to_units(), units);
        }
        if let Some(c) = row["masked"].as_array() {
            let units: Vec<u16> = serde_json::from_value(c[0].clone()).unwrap();
            let attr = serde_json::from_value(c[1].clone()).unwrap();
            let json = json_language().configure(Some(true), None);
            let base = html_language().with_attribute_mount(
                attr,
                None,
                UnitMountParser::new(move |u, r| json.parse_utf16_ranges(u, r)),
            );
            check_rejection(states(&units, attach_html(kind, &base)), &c[2]);
        }
    }
}
