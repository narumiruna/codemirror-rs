use std::{future::ready, ops::Range, sync::Arc};

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorSelection, EditorState, Extension, LanguageData, Transaction,
    language::{
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        fold::foldable_in_state,
        get_indentation,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeLoad, MarkdownCodeParser, MarkdownCodeSelection,
            MarkdownConfig, MarkdownParserConfig, markdown_snapshot, markdown_with_parser,
            plan_markdown_refresh,
        },
    },
    language_data::{
        CatalogLanguageExt, LANGUAGES, NativeLanguageSupport, XmlCompletionSource, cpp_language,
        deferred_catalog_code_languages, java_language, json_language, rust_language,
        wast_language, xml_language, yaml_language,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/markdown_catalog_lr_services.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
}

#[test]
fn fixture_pins_match_the_manifest() {
    let row = rows().next().unwrap();
    let packages = row["packages"].as_array().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pins = ["packages", "referenceDependencies", "runtimeDependencies"]
        .into_iter()
        .flat_map(|key| manifest[key].as_array().unwrap());
    let names = [
        "@codemirror/lang-markdown",
        "@codemirror/language-data",
        "@codemirror/state",
        "@codemirror/language",
        "@codemirror/lang-cpp",
        "@lezer/cpp",
        "@codemirror/lang-java",
        "@lezer/java",
        "@codemirror/lang-json",
        "@lezer/json",
        "@codemirror/lang-rust",
        "@lezer/rust",
        "@codemirror/lang-wast",
        "@codemirror/lang-xml",
        "@lezer/xml",
        "@codemirror/lang-yaml",
        "@lezer/yaml",
    ];
    assert_eq!(packages.len(), names.len());
    for (pin, name) in packages.iter().zip(names) {
        assert_eq!(pin["name"], name);
        let expected = pins.clone().find(|entry| entry["name"] == name).unwrap();
        for key in ["version", "tarball", "integrity", "commit"] {
            assert_eq!(pin[key], expected[key], "{name}: {key}");
        }
    }
}

fn fence(source: &str) -> Range<usize> {
    source.find("```").unwrap()..source.rfind("```").unwrap() + 3
}

fn check_case(
    id: &'static str,
    data: Extension,
    retained: impl FnOnce(NativeLanguageSupport) -> MarkdownCodeParser,
    active: impl Fn(&EditorState, usize) -> bool,
) {
    let row = rows().find(|row| row["id"] == id).unwrap();
    let source = row["source"].as_str().unwrap();
    let info = row["info"].as_str().unwrap();
    let line = row["line"].as_u64().unwrap() as usize;
    let probe = row["probe"].as_str().unwrap();
    let description = LANGUAGES
        .iter()
        .find(|entry| row["name"] == entry.name)
        .unwrap();
    let recipe = MarkdownCodeParser::Native(description.built_in().unwrap());
    let load = description.catalog_support_load().unwrap();
    let config = |code_languages| MarkdownParserConfig {
        code_languages: Some(code_languages),
        ..Default::default()
    };
    let deferred = config(deferred_catalog_code_languages(None));
    let open = |parser| {
        EditorState::with_extensions(
            source,
            Extension::group([
                markdown_with_parser(
                    MarkdownConfig {
                        complete_html_tags: false,
                        ..Default::default()
                    },
                    parser,
                ),
                bracket_matching(BracketMatchingOptions::default()),
                data.clone(),
            ]),
        )
        .unwrap()
    };
    let inspect = |state: &EditorState| {
        let text = state.text();
        let span = |r: Range<usize>| [r.start, r.end];
        let block = text.line(line).unwrap().range;
        let next = text.line(line + 1).unwrap().range;
        let at = block.start
            + 2
            + text.as_str()[block.start + 2..block.end]
                .find(probe)
                .unwrap();
        let site = next.start + text.as_str()[next.clone()].find('界').unwrap();
        let mut caret = state.clone();
        caret
            .update(Transaction::default().with_selection(EditorSelection::single(at, at)))
            .unwrap();
        let bracket = state_bracket_matches(&caret).unwrap();
        let mut result = json!({
            "fold": foldable_in_state(state, block.start, block.end).map(span),
            "bracket": bracket.first().map(|hit| json!([span(hit.start.clone()), hit.end.clone().map(span), hit.matched])),
            "indent": get_indentation(state, next.start + 3, Default::default(), None).unwrap(),
            "active": active(state, site),
            "markers": state.language_data_at::<&str>("fenceProbe", site, Assoc::After),
            "autocomplete": state.language_data_at::<XmlCompletionSource>("autocomplete", site, Assoc::After).len(),
        });
        if matches!(id, "wast" | "xml") {
            let mut positions = Vec::new();
            for n in line..=line + 3 {
                let Range { start, end } = text.line(n).unwrap().range;
                positions.extend([start, start + 1, start + 2, start + 3, end]);
            }
            positions.dedup();
            result["indentBoundaries"] = json!(
                positions
                    .into_iter()
                    .map(|at| (
                        at,
                        get_indentation(state, at, Default::default(), None).unwrap()
                    ))
                    .collect::<Vec<_>>()
            );
        }
        result
    };
    let mounted = |state: &EditorState, parser: &MarkdownCodeParser| {
        markdown_snapshot(state)
            .unwrap()
            .published_markdown_code_parser(&fence(state.text().as_str()))
            == Some(parser)
    };
    assert!(load.support().is_none());
    assert!(deferred.code_parser(info).is_none());
    let cold = open(deferred.clone());
    let original = markdown_snapshot(&cold).unwrap();
    assert!(
        original
            .published_markdown_code_parser(&fence(source))
            .is_none()
    );
    assert!(plan_markdown_refresh(&cold).unwrap().is_none());
    assert_eq!(inspect(&cold), row["pending"], "{id}: pending");

    let attempt = load.pending_load().unwrap();
    assert!(attempt.same_attempt(&load.load()));
    let stock = retained(*attempt.now_or_never().unwrap().unwrap());
    assert!(Arc::ptr_eq(&original, &markdown_snapshot(&cold).unwrap()));
    assert_eq!(
        inspect(&cold),
        row["pending"],
        "{id}: loaded but unpublished"
    );

    let mut state = cold.clone();
    state
        .update(plan_markdown_refresh(&cold).unwrap().unwrap())
        .unwrap();
    assert_eq!(state.text(), cold.text());
    assert_eq!(state.selection(), cold.selection());
    assert!(plan_markdown_refresh(&state).unwrap().is_none());
    assert_eq!(
        json!([
            deferred.code_parser(info).as_ref() == Some(&stock),
            mounted(&state, &stock),
            inspect(&state)
        ]),
        json!([true, true, row["published"]]),
        "{id}: queried parser identity, mounted parser identity, and published services",
    );
    let warm = open(deferred);
    assert!(mounted(&warm, &stock));
    assert_eq!(inspect(&warm), row["published"], "{id}: warm");

    let prior = state.clone();
    let at = row["editAt"].as_u64().unwrap() as usize;
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(at..at, "!")).unwrap(),
        ))
        .unwrap();
    assert!(mounted(&state, &stock));
    assert_eq!(inspect(&state), row["edited"], "{id}: edited");
    assert_eq!(
        inspect(&prior),
        row["published"],
        "{id}: retained published state"
    );
    assert_eq!(
        inspect(&cold),
        row["pending"],
        "{id}: retained pending state"
    );

    // Eager catalog choices and custom loads of bare recipes stay untyped.
    let eager = config(MarkdownCodeLanguages::Catalog(LANGUAGES.into()));
    assert!(eager.code_parser(info).as_ref() == Some(&recipe));
    let eager = open(eager);
    assert!(mounted(&eager, &recipe));
    if id == "wast" {
        assert_eq!(inspect(&eager)["bracket"], row["pending"]["bracket"]);
    }
    let language = recipe.language();
    let custom = Arc::new(MarkdownCodeLoad::new(description, move |_| {
        ready(Ok(language.support()))
    }));
    custom.load().now_or_never().unwrap().unwrap();
    let bare = config(MarkdownCodeLanguages::Deferred {
        resolve: Arc::new(move |_| Some(MarkdownCodeSelection::Load(Arc::clone(&custom)))),
        fallback: None,
    });
    assert!(bare.code_parser(info).as_ref() == Some(&recipe));
    let bare = open(bare);
    assert!(mounted(&bare, &recipe));
    if id == "wast" {
        assert_eq!(inspect(&bare)["bracket"], row["pending"]["bracket"]);
    }
    if matches!(id, "wast" | "xml") {
        for (mode, state) in [("eager", &eager), ("bare", &bare)] {
            let start = state.text().line(line + 1).unwrap().range.start;
            for at in start..=start + 2 {
                assert_eq!(
                    get_indentation(state, at, Default::default(), None).unwrap(),
                    None,
                    "{id}: {mode} recipe cannot enter at byte {at}",
                );
            }
        }
    }
}

macro_rules! parity_case {
    ($id:ident, $getter:ident, $variant:ident) => {
        #[test]
        fn $id() {
            let language = $getter();
            check_case(
                stringify!($id),
                language.data(LanguageData::default().with("fenceProbe", stringify!($id))),
                |support| MarkdownCodeParser::$variant(support.$getter().unwrap().clone()),
                |state, site| language.is_active_at(state, site, Assoc::After),
            );
        }
    };
}

parity_case!(cpp, cpp_language, Cpp);
parity_case!(java, java_language, Java);
parity_case!(json, json_language, Json);
parity_case!(rust, rust_language, Rust);
parity_case!(wast, wast_language, Wast);
parity_case!(xml, xml_language, Xml);
parity_case!(yaml, yaml_language, Yaml);
