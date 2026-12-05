//! Root HTML parser identity and editor data from the exact upstream pins.

use std::{
    ops::Range,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, ConfigurationError, EditError, EditorState, Extension,
    Precedence, Transaction,
    autocomplete::brackets::close_brackets_enabled,
    language::{
        LanguageData,
        html::{HtmlBase, HtmlEmbeddedDocument, HtmlMountParser},
        javascript::JavascriptOptions,
        json::JsonDocument,
        lezer::{LANGUAGE_DATA, LanguageFacet, NodeProp},
    },
    language_data::{
        CatalogLanguageExt as _, CloseBracketData, JsonLanguage, LANGUAGES, LanguageDescription,
        NativeLanguage, NativeSyntax, ScriptCompletionSource, attached_language_snapshot,
        html_with_base, json_language,
    },
    lint::LintConfiguration,
};
use serde_json::{Value, json};

fn word_data(word: &'static str) -> LanguageData {
    LanguageData::default().with("wordChars", word)
}

fn base(parser: HtmlMountParser) -> Extension {
    html_with_base(HtmlBase::default().with_body(
        "script",
        |attrs| {
            attrs.get("type") == Some(&"application/json")
                && attrs.get("data-mode") == Some(&"typed")
        },
        parser,
    ))
}

fn stock_html() -> Extension {
    let entry = LanguageDescription::match_name(LANGUAGES, "HTML", false).unwrap();
    let mut load = std::pin::pin!(entry.catalog_support_load().unwrap().load());
    let Poll::Ready(Ok(support)) = load.as_mut().poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("expected stock HTML support");
    };
    support.extension().unwrap()
}

fn byte_ranges(ranges: impl IntoIterator<Item = Range<usize>>) -> Vec<[usize; 2]> {
    ranges.into_iter().map(|r| [r.start, r.end]).collect()
}

fn compare(
    state: &EditorState,
    row: &Value,
    configured: &JsonLanguage,
    marker: &NodeProp<&'static str>,
) {
    let step = row["step"].as_str().unwrap();
    let source = row["source"].as_str().unwrap();
    assert_eq!(state.text().as_str(), source, "{step}");
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Html(html) = snapshot.syntax() else {
        panic!("expected the HTML root to remain active");
    };
    assert!(JsonLanguage::active_name(state).is_none());
    assert!(!LintConfiguration::get(state).has_sources());
    assert!(!close_brackets_enabled(state).unwrap());
    let regions = [json_language(), configured].map(|lang| byte_ranges(lang.find_regions(state)));
    assert_eq!(json!(regions), row["json"], "{step}: JSON regions");
    let js_regions = snapshot
        .javascript_regions()
        .into_iter()
        .map(|(language, range)| {
            assert_eq!(
                language,
                NativeLanguage::Javascript(JavascriptOptions::default())
            );
            range
        });
    assert_eq!(
        json!(byte_ranges(js_regions)),
        row["js"],
        "{step}: JS regions"
    );
    let mounts: Vec<_> = html
        .mounts()
        .iter()
        .map(|mount| {
            let range = mount.range();
            let raw = &source[range.clone()];
            let at = range.start + 2;
            let (kind, prop) = if let Some(json) = mount.json_document() {
                let root = json.root();
                let prop = root.node_type().prop(marker).copied();
                assert_eq!(json.text().as_str(), raw);
                assert_eq!(
                    snapshot.language_at(at, Assoc::After),
                    Some(NativeLanguage::Json)
                );
                // Snapshot metadata contains only defaults, not the state's facet inputs.
                let words: Vec<_> = snapshot
                    .data_at(range.start, Assoc::Before)
                    .into_iter()
                    .filter_map(|row| row.get::<&str>("wordChars").copied())
                    .collect();
                if prop == Some("alternate") {
                    assert_eq!(words, ["alternate-base"]);
                } else {
                    assert!(words.is_empty());
                    let configured_root = configured.node_types().find(|row| row.is_top()).unwrap();
                    assert_eq!(root.node_type().id(), configured_root.id());
                    let data = snapshot.data_at(range.end, Assoc::After);
                    assert_eq!(
                        data[0]
                            .get::<CloseBracketData>("closeBrackets")
                            .unwrap()
                            .brackets,
                        Some(&["[", "{", "\""][..])
                    );
                }
                (root.kind().name(), prop)
            } else {
                let HtmlEmbeddedDocument::Javascript(js) = mount.document() else {
                    panic!("expected the stock script expression");
                };
                assert_eq!(js.text().as_str(), raw);
                (js.root().kind().name(), None)
            };
            ([range.start, range.end], kind, prop)
        })
        .collect();
    assert_eq!(json!(mounts), row["mounts"], "{step}: root rows");
    for probe in row["probes"].as_array().unwrap() {
        let at: usize = serde_json::from_value(probe[0].clone()).unwrap();
        for (i, side) in [Assoc::Before, Assoc::After].into_iter().enumerate() {
            let active =
                [json_language(), configured].map(|lang| lang.is_active_at(state, at, side));
            let actual = json!({
                "active": active,
                "words": state.language_data_at::<&str>("wordChars", at, side),
                "brackets": state.language_data_at::<CloseBracketData>("closeBrackets", at, side)
                    .into_iter().map(|datum| datum.brackets).collect::<Vec<_>>(),
                "indent": state.language_data_at::<fn(&str) -> bool>("indentOnInput", at, side)
                    .into_iter().map(|rule| [" }", " ]"].map(rule)).collect::<Vec<_>>(),
                "completions": state.language_data_at::<ScriptCompletionSource>("autocomplete", at, side).len(),
            });
            assert_eq!(actual, probe[i + 1], "{step} at byte {at}, {side:?}");
        }
    }
    let invalid = source.find('😀').unwrap() + 1;
    assert!(!configured.is_active_at(state, invalid, Assoc::Before));
    assert!(
        state
            .language_data_at::<&str>("wordChars", invalid, Assoc::Before)
            .is_empty()
    );
}

#[test]
fn pinned_mount_identity_and_data_follow_the_route() {
    let rows: Vec<Value> = include_str!("fixtures/html_json_mount_identity.jsonl")
        .lines()
        .skip(1)
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let marker = NodeProp::new();
    let ordinary = json_language().data(word_data("ordinary"));
    let configured = json_language()
        .configure(Some(true), Some("script-json"))
        .with_node_props(&[marker.add(|row| row.is_top().then_some("configured"))]);
    let alternate = LanguageFacet::new(Some(word_data("alternate-base")));
    let alternate_root = configured.with_node_props(&[
        marker.add(|row| row.is_top().then_some("alternate")),
        LANGUAGE_DATA.add({
            let alternate = alternate.clone();
            move |row| row.is_top().then(|| Some(alternate.clone()))
        }),
    ]);
    let data = Compartment::new();
    let open = |row: &Value, extension| {
        EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            Extension::group([
                extension,
                ordinary.clone(),
                data.of(configured
                    .data(word_data("high"))
                    .with_precedence(Precedence::High)),
                alternate.of(word_data("alternate-entry")),
            ]),
        )
        .unwrap()
    };
    compare(
        &open(&rows[0], stock_html()),
        &rows[0],
        &configured,
        &marker,
    );
    compare(
        &open(&rows[1], base(HtmlMountParser::json(alternate_root))),
        &rows[1],
        &configured,
        &marker,
    );
    let before = &rows[2];
    let mut state = open(before, base(HtmlMountParser::json(configured.clone())));
    let retained = state.clone();
    let snapshot = attached_language_snapshot(&state).unwrap();
    compare(&state, before, &configured, &marker);
    state
        .update(Transaction::default().with_effects([data.reconfigure(Extension::default())]))
        .unwrap();
    assert!(Arc::ptr_eq(
        &snapshot,
        &attached_language_snapshot(&state).unwrap()
    ));
    compare(&state, &rows[3], &configured, &marker);
    for row in &rows[4..] {
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        state
            .update(Transaction::new(
                ChangeSet::single(Change::new(from..to, insert)).unwrap(),
            ))
            .unwrap();
        compare(&state, row, &configured, &marker);
    }
    assert!(Arc::ptr_eq(
        &snapshot,
        &attached_language_snapshot(&retained).unwrap()
    ));
    compare(&retained, before, &configured, &marker);
}

#[test]
fn generic_callbacks_do_not_acquire_json_identity_by_name_or_tree_type() {
    let source = r#"<script type="application/json" data-mode="typed">{}</script>"#;
    let extension = base(HtmlMountParser::new("json", JsonDocument::parse));
    let state = EditorState::with_extensions(source, extension).unwrap();
    let at = source.find('{').unwrap() + 1;
    let json = json_language();
    assert!(!json.is_active_at(&state, at, Assoc::After));
    assert!(json.find_regions(&state).is_empty());
    assert!(
        state
            .language_data_at::<CloseBracketData>("closeBrackets", at, Assoc::After)
            .is_empty()
    );
    assert!(
        attached_language_snapshot(&state)
            .unwrap()
            .javascript_regions()
            .is_empty()
    );
}

#[test]
fn strict_root_html_reports_child_errors_without_changing_the_snapshot() {
    let source = "漢😀\r\n<script type=application/json data-mode=typed>[]</script>";
    let start = source.find('[').unwrap();
    let strict = json_language().configure(Some(true), None);
    let expected = strict
        .parse("undefined")
        .unwrap_err()
        .map_offset(|at| start + at);
    let extension = base(HtmlMountParser::json(strict));
    let Err(ConfigurationError::StrictSyntax(error)) =
        EditorState::with_extensions(source.replace("[]", "undefined"), extension.clone())
    else {
        panic!("expected the strict mount to reject the initial state")
    };
    assert_eq!(error, expected);

    let mut state = EditorState::with_extensions(source, extension).unwrap();
    let snapshot = attached_language_snapshot(&state).unwrap();
    let changes = ChangeSet::single(Change::new(start..start + 2, "undefined")).unwrap();
    assert_eq!(
        state.update(Transaction::new(changes)),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            expected
        )))
    );
    assert_eq!(state.text().as_str(), source);
    assert!(Arc::ptr_eq(
        &snapshot,
        &attached_language_snapshot(&state).unwrap()
    ));
}
