use std::sync::Arc;

use codemirror_autocomplete::autocomplete::{
    brackets::utf16::CloseBracketData,
    utf16::{Completion, CompletionSource, completion_sources_at},
};
use codemirror_languages::language::{
    UnitMountParser,
    angular::*,
    html::{HtmlLanguage, html_language},
    javascript::{JavascriptTop, javascript_language},
    jinja::*,
    liquid::*,
    php::*,
    vue::*,
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{Compartment, EditorSelection, EditorState, Extension, TextInput, TransactionSpec},
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/template_package_exports.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
}

fn state(doc: &str, ext: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0),
        ext,
    )
    .unwrap()
}

fn replace(s: &EditorState, slot: &Compartment, ext: Extension) -> EditorState {
    s.prepare_transaction(&[TransactionSpec {
        effects: &[slot.reconfigure(ext)],
        ..Default::default()
    }])
    .unwrap()
    .apply()
    .unwrap()
    .state
}

fn parser(kind: &str, bare: bool) -> Extension {
    match (kind, bare) {
        ("angular", true) => angular_language_utf16_extension(),
        ("angular", false) => angular_extension(),
        ("vue", true) => vue_language_utf16_extension(),
        ("vue", false) => vue_extension(),
        ("jinja", true) => jinja_language().with_html_overlay().utf16_extension(),
        ("jinja", false) => jinja_utf16_extension(),
        ("liquid", true) => liquid_language().with_html_overlay().utf16_extension(),
        ("liquid", false) => liquid_utf16_extension(),
        ("php", true) => php_language().utf16_extension(),
        ("php", false) => php_utf16_extension(),
        _ => unreachable!(),
    }
}

fn configured(kind: &str, html: &HtmlLanguage) -> Extension {
    match kind {
        "angular" => angular_utf16_with_html_base(html, Extension::default()),
        "vue" => vue_utf16_with_html_base(html, Extension::default()),
        "jinja" => jinja_language().with_html_base(html).utf16_extension(),
        "liquid" => liquid_language().with_html_base(html).utf16_extension(),
        _ => php_language().with_html_base(html).utf16_extension(),
    }
}

fn snapshot(kind: &str, s: &EditorState) -> (Arc<dyn std::any::Any>, String, bool) {
    macro_rules! outer {
        ($get:ident) => {{
            let p = $get(s).unwrap().unwrap();
            (
                p.clone(),
                p.tree().root().name().into(),
                p.base_overlay().is_some(),
            )
        }};
    }
    macro_rules! html {
        ($get:ident) => {{
            let p = $get(s).unwrap().unwrap();
            (p.clone(), p.host().tree().root().name().into(), false)
        }};
    }
    match kind {
        "angular" => html!(angular_syntax_utf16),
        "vue" => html!(vue_syntax_utf16),
        "jinja" => outer!(jinja_syntax_utf16),
        "liquid" => outer!(liquid_syntax_utf16),
        _ => outer!(php_syntax_utf16),
    }
}

#[test]
fn bare_exports_and_factories_keep_the_pinned_identity_and_support_order() {
    for row in rows().filter(|r| r.get("stages").is_some()) {
        let kind = row["kind"].as_str().unwrap();
        let doc = row["doc"].as_str().unwrap();
        let bare = parser(kind, true);
        let slot = Compartment::new();
        let extra = html_language().utf16_data(LanguageData::default().with(
            "closeBrackets",
            CloseBracketData {
                brackets: Some(vec!["user".encode_utf16().collect()]),
                ..Default::default()
            },
        ));
        let mut s = state(doc, Extension::group([slot.of(bare.clone()), extra]));
        for (expected, ext) in row["stages"].as_array().unwrap().iter().zip([
            bare.clone(),
            parser(kind, false),
            parser(kind, false),
            bare,
        ]) {
            let next = replace(&s, &slot, ext);
            let (syntax, root, overlay) = snapshot(kind, &next);
            let same = Arc::ptr_eq(&snapshot(kind, &s).0, &syntax);
            let brackets: Vec<_> = next
                .language_data_at::<CloseBracketData>("closeBrackets", 1, Assoc::Before)
                .unwrap()
                .into_iter()
                .map(|row| {
                    row.brackets.map(|b| {
                        b.iter()
                            .map(|s| String::from_utf16(s).unwrap())
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            let indent = next
                .language_data_at::<fn(&[u16]) -> bool>("indentOnInput", 1, Assoc::Before)
                .unwrap()
                .len();
            let sources = completion_sources_at(&next, 1).unwrap().len();
            assert_eq!(
                json!({"root":root,"overlay":overlay,"brackets":brackets,"indent":indent,"sources":sources,"same":same}),
                *expected,
                "{kind}"
            );
            s = next;
        }
        let explicit = replace(
            &s,
            &slot,
            configured(kind, &html_language().with_stock_mounts()),
        );
        assert_eq!(
            json!(Arc::ptr_eq(
                &snapshot(kind, &s).0,
                &snapshot(kind, &explicit).0
            )),
            row["explicitStock"],
            "{kind} explicit stock HTML"
        );
        let pair = state(
            doc,
            Extension::group([parser(kind, false), parser(kind, false)]),
        );
        let at = row["repeated"]["at"].as_u64().unwrap() as usize;
        let data_at = |at| {
            pair.language_data_at::<CompletionSource>("autocomplete", at, Assoc::Before)
                .unwrap()
        };
        let sources = data_at(at);
        let unique = sources
            .iter()
            .enumerate()
            .filter(|(i, src)| !sources[..*i].iter().any(|s| Arc::ptr_eq(s, src)))
            .count();
        assert_eq!(
            json!({"at":at,"count":sources.len(),"unique":unique,"html":data_at(1).len()}),
            row["repeated"],
            "{kind} repeated factory"
        );
        let html = html_language().with_stock_mounts().with_attribute_mount(
            "test".encode_utf16().collect(),
            None,
            UnitMountParser::javascript(
                javascript_language(Default::default()),
                JavascriptTop::Script,
            ),
        );
        let a = state(doc, slot.of(configured(kind, &html)));
        let b = replace(&a, &slot, configured(kind, &html));
        assert_eq!(
            json!(Arc::ptr_eq(&snapshot(kind, &a).0, &snapshot(kind, &b).0)),
            row["sameBase"],
            "{kind} same base"
        );
    }
}

#[test]
fn standalone_completion_queries_the_active_tree_or_empty_state() {
    assert_ne!(
        codemirror_languages::language::jinja::close_percent_brace_input_utf16(),
        codemirror_languages::language::liquid::close_percent_brace_input_utf16()
    );
    for r in rows().filter(|r| r.get("host").is_some()) {
        let kind = r["kind"].as_str().unwrap();
        let doc = r["doc"].as_str().unwrap();
        let s = state(
            doc,
            if r["host"] == "js" {
                javascript_language(Default::default()).utf16_extension()
            } else {
                Extension::default()
            },
        );
        let config = TemplateUnitCompletionConfig {
            variables: Arc::new([Arc::new(
                (&Completion::new(&"mine".encode_utf16().collect::<Vec<_>>())).into(),
            )]),
            ..Default::default()
        };
        let source = if kind == "jinja" {
            jinja_completion_source_with_utf16(config)
        } else {
            liquid_completion_source_with_utf16(config)
        };
        for (key, explicit) in [("implicit", false), ("explicit", true)] {
            let result = source(&s, r["at"].as_u64().unwrap() as usize, explicit)
                .unwrap()
                .map(|v| {
                    json!([
                        v.from,
                        String::from_utf16(&v.options[0].label).unwrap(),
                        v.options.len()
                    ])
                });
            assert_eq!(json!(result), r[key], "{kind} {doc} {key}");
        }
    }
}
