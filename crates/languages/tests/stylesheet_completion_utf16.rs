use std::{collections::HashMap, sync::Arc};

use codemirror_autocomplete::autocomplete::utf16::{
    CompletionSource, CompletionSourceResult, PickedCompletion, completion_sources_at,
};
use codemirror_languages::language::{
    css::utf16::{CssPropertySnapshot, css_completion_source, css_extension},
    less::{
        less_language, less_syntax_utf16,
        utf16::{less_completion_source, less_completion_support, less_extension},
    },
    lezer::{LANGUAGE_DATA, SyntaxTree},
    sass::{
        SassDialect, SassTop, sass_language, sass_syntax_utf16,
        utf16::{sass_completion_source, sass_completion_support, sass_extension},
    },
};
use codemirror_state::utf16::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
    TextInput, TransactionPlan,
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/stylesheet_completion_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn units(value: &Value) -> Vec<Vec<u16>> {
    serde_json::from_value(value.clone()).unwrap()
}

fn state(lines: &[Vec<u16>], extension: Extension) -> EditorState {
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default()
                .with_line_separator(&[u16::from(b'|')])
                .into(),
            extension,
        ]),
    )
    .unwrap()
}

fn assert_direct_tree(tree: &SyntaxTree, state: &EditorState) {
    assert_eq!(tree.root().range(), 0..state.text().len());
    assert!(!tree.has_incremental_state());
}

fn dialect(name: &str) -> SassDialect {
    match name {
        "scss" => SassDialect::Scss,
        "indented" => SassDialect::Indented,
        _ => panic!("unexpected Sass dialect: {name}"),
    }
}

fn stock(name: &str) -> (Extension, &'static CompletionSource) {
    match name {
        "css" => (css_extension(), css_completion_source()),
        "less" => (less_extension(), less_completion_source()),
        name => (sass_extension(dialect(name)), sass_completion_source()),
    }
}

// The pinned query oracle calls forceParsing before reading the source.
fn full(s: EditorState) -> EditorState {
    use codemirror_languages::language::{
        css::CssUnitViewport, less::LessUnitViewport, sass::SassUnitViewport,
    };
    let end = s.text().len();
    CssUnitViewport::default()
        .force(&s, end, usize::MAX)
        .unwrap()
        .or_else(|| {
            LessUnitViewport::default()
                .force(&s, end, usize::MAX)
                .unwrap()
        })
        .or_else(|| {
            SassUnitViewport::default()
                .force(&s, end, usize::MAX)
                .unwrap()
        })
        .map_or(s, |tr| tr.state)
}

fn options(result: &CompletionSourceResult) -> Value {
    json!(
        result
            .options
            .iter()
            .map(|item| {
                let kind = String::from_utf16(item.kind.as_ref().unwrap()).unwrap();
                (&item.label, kind, &item.insert)
            })
            .collect::<Vec<_>>()
    )
}

#[test]
fn direct_stylesheet_completions_match_the_pinned_sources() {
    let mut rows = rows();
    let samples = units(&rows.next().unwrap()["samples"]);
    let mut fixed = HashMap::new();
    let mut shared_options: HashMap<String, Arc<[Arc<PickedCompletion>]>> = HashMap::new();
    let mut style = Extension::default();
    for row in rows {
        if let Some(key) = row["fixed"].as_str() {
            fixed.insert(key.to_owned(), row["options"].clone());
            continue;
        }
        if row["styleKeys"].is_array() {
            style = CssPropertySnapshot::from_style_keys(units(&row["styleKeys"])).extension();
            continue;
        }
        let Some(name) = row["name"].as_str() else {
            continue;
        };
        let mut lines = units(&row["lines"]);
        let padding: usize = serde_json::from_value(row["padding"].clone()).unwrap();
        if padding != 0 {
            lines[0].splice(
                ..0,
                "/*".encode_utf16()
                    .chain(std::iter::repeat_n(u16::from(b'x'), padding))
                    .chain("*/".encode_utf16()),
            );
        }
        let language = row["dialect"].as_str().unwrap();
        let (mut extension, stock_source) = stock(language);
        if row["top"] == "Styles" {
            let language = sass_language(dialect(language)).configure(Some(SassTop::Styles), None);
            extension = Extension::group([language.utf16_extension(), sass_completion_support()]);
        }
        if row["styled"] == true {
            extension = Extension::group([extension, style.clone()]);
        }
        let state = full(state(&lines, extension));
        let pos: usize = serde_json::from_value(row["pos"].clone()).unwrap();
        let sources = completion_sources_at(&state, pos).unwrap();
        let [source] = sources.as_slice() else {
            panic!("{language}: {name}: expected one source")
        };
        assert!(Arc::ptr_eq(source, stock_source));
        assert!(
            source(&state, state.text().len() + 1, true)
                .unwrap()
                .is_none()
        );
        for (i, explicit) in [false, true].into_iter().enumerate() {
            let info = format!(
                "{language}: {name} (oracle node {}, explicit={explicit})",
                row["node"]
            );
            let expected = &row["results"][i];
            let got = source(&state, pos, explicit).unwrap();
            if expected.is_null() {
                assert!(got.is_none(), "{info}: unexpected result");
                continue;
            }
            let got = got.unwrap_or_else(|| panic!("{info}: missing result"));
            assert_eq!(json!(got.from), expected["from"], "{info}");
            assert_eq!(got.to, None, "{info}");
            assert_eq!(got.ready(pos).range, got.from..pos, "{info}");
            assert!(got.filter, "{info}");
            let again = source(&state, pos, explicit).unwrap().unwrap();
            let shared = expected["shared"].as_bool().unwrap();
            assert_eq!(Arc::ptr_eq(&got.options, &again.options), shared, "{info}");
            for (a, b) in got.options.iter().zip(again.options.iter()) {
                assert_eq!(Arc::ptr_eq(a, b), shared, "{info}");
            }
            let expected_options = if let Some(key) = expected["fixed"].as_str() {
                if shared {
                    let first = shared_options
                        .entry(key.to_owned())
                        .or_insert_with(|| got.options.clone());
                    assert!(Arc::ptr_eq(first, &got.options), "{info}");
                }
                &fixed[key]
            } else {
                &expected["options"]
            };
            assert_eq!(&options(&got), expected_options, "{info}");
            let valid = got.valid_for.unwrap();
            let matches: Vec<_> = samples
                .iter()
                .map(|s| valid(s, 0..s.len(), &state))
                .collect();
            assert_eq!(json!(matches), expected["validity"], "{info}");
        }
    }
}

#[test]
fn support_lifecycle_keeps_syntax_and_source_registration_separate() {
    assert!(!Arc::ptr_eq(
        less_completion_source(),
        sass_completion_source()
    ));
    assert!(!Arc::ptr_eq(
        less_completion_source(),
        css_completion_source()
    ));
    assert!(!Arc::ptr_eq(
        sass_completion_source(),
        css_completion_source()
    ));
    for row in rows().filter(|row| row["lifecycle"].is_array()) {
        let slot = Compartment::new();
        let name = row["dialect"].as_str().unwrap();
        let (bundle, source) = stock(name);
        let (syntax, support, other_source) = if name == "less" {
            (
                less_language().utf16_extension(),
                less_completion_support(),
                sass_completion_source(),
            )
        } else {
            (
                sass_language(dialect(name)).utf16_extension(),
                sass_completion_support(),
                less_completion_source(),
            )
        };
        let start = state(
            &["article {}".encode_utf16().collect()],
            slot.of(syntax.clone()),
        );
        let reconfigure = |state: &EditorState, extension| {
            let mut txn = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
            txn.effects.push(slot.reconfigure(extension));
            txn.apply(state).unwrap().state
        };
        let attached = reconfigure(&start, bundle);
        let repeated = reconfigure(&attached, Extension::group([stock(name).0, stock(name).0]));
        let bare = reconfigure(&repeated, syntax);
        let no_parser = reconfigure(&bare, support);
        let pos = 2;
        let snapshots = [&start, &attached, &repeated, &bare, &no_parser, &attached];
        let counts = snapshots.map(|state| {
            let found = completion_sources_at(state, pos).unwrap();
            assert!(found.iter().all(|entry| Arc::ptr_eq(entry, source)));
            found.len()
        });
        assert_eq!(json!(counts), row["lifecycle"], "{name}");
        for snapshot in [&start, &attached, &bare] {
            if name == "less" {
                assert_direct_tree(
                    less_syntax_utf16(snapshot).unwrap().unwrap().tree(),
                    snapshot,
                );
            } else {
                let syntax = sass_syntax_utf16(snapshot).unwrap().unwrap();
                assert_eq!(syntax.language().dialect(), dialect(name));
                assert_direct_tree(syntax.tree(), snapshot);
            }
            assert!(source(snapshot, pos, true).unwrap().is_some());
            // Manual callbacks are not routed by the facet. Only registration is.
            for manual in [other_source, css_completion_source()] {
                assert!(manual(snapshot, pos, true).unwrap().is_some());
            }
        }
        assert!(less_syntax_utf16(&no_parser).unwrap().is_none());
        assert!(sass_syntax_utf16(&no_parser).unwrap().is_none());
        assert!(source(&no_parser, pos, true).unwrap().is_none());
    }
}

#[test]
fn large_variable_options_follow_the_published_snapshot() {
    for (name, sigil) in [("less", '@'), ("scss", '$'), ("indented", '$')] {
        let (bundle, source) = stock(name);
        let declaration = format!("{sigil}Tone: red");
        let sheet = if name == "indented" {
            vec![
                format!("/*{}*/", "x".repeat(4096)),
                declaration.clone(),
                "a".into(),
                format!("  color: {sigil}Tone"),
                String::new(),
            ]
        } else {
            vec![format!(
                "/*{}*/{declaration}; a {{ color: {sigil}Tone; }}",
                "x".repeat(4096)
            )]
        };
        let input: Vec<_> = sheet
            .iter()
            .map(|line| line.encode_utf16().collect())
            .collect();
        let state = full(state(&input, bundle));
        let sheet = sheet.join("\n");
        let declaration_at = sheet.find(&declaration).unwrap();
        let reference_at = sheet.rfind(&format!("{sigil}Tone")).unwrap();
        let query = |state, pos| source(state, pos, false).unwrap().unwrap().options;
        let original = query(&state, declaration_at + 2);
        assert_eq!(
            original[0].label,
            format!("{sigil}Tone").encode_utf16().collect::<Vec<_>>()
        );
        assert!(Arc::ptr_eq(&original, &query(&state, reference_at + 2)));
        let len = state.text().len();
        let selected = state
            .update(
                &ChangeSet::of(len, []).unwrap(),
                Some(EditorSelection::single(2, 2)),
            )
            .unwrap()
            .state;
        assert!(Arc::ptr_eq(&original, &query(&selected, reference_at + 2)));
        let change = Change::new(
            declaration_at + 1..declaration_at + 5,
            state
                .to_text(&"Neon".encode_utf16().collect::<Vec<_>>())
                .unwrap(),
        );
        let edited = state
            .update(&ChangeSet::of(len, [change]).unwrap(), None)
            .unwrap()
            .state;
        // The edit's 20 ms parse slice can stop before the reference. Publish
        // the full edited tree before comparing its options with the original.
        let edited = full(edited);
        let new = query(&edited, reference_at + 2);
        assert!(!Arc::ptr_eq(&original, &new));
        assert_eq!(
            new[0].label,
            format!("{sigil}Neon").encode_utf16().collect::<Vec<_>>()
        );
        assert!(Arc::ptr_eq(&new, &query(&edited, declaration_at + 2)));
        assert!(Arc::ptr_eq(&original, &query(&state, reference_at + 2)));
    }
}

#[test]
fn direct_callback_uses_configured_syntax_even_without_the_stock_root_datum() {
    let language = sass_language(SassDialect::Scss)
        .configure(Some(SassTop::Styles), Some(true))
        .with_node_props(&[LANGUAGE_DATA.add(|node| node.is_top().then_some(None))]);
    let state = state(
        &["$Tone: red; color: $Tone;".encode_utf16().collect()],
        Extension::group([
            language.utf16_extension(),
            sass_completion_support(),
            less_completion_support(),
        ]),
    );
    assert_eq!(
        sass_syntax_utf16(&state)
            .unwrap()
            .unwrap()
            .tree()
            .root()
            .name(),
        "Styles"
    );
    let at = 21;
    assert!(completion_sources_at(&state, at).unwrap().is_empty());
    assert!(
        less_completion_source()(&state, at, false)
            .unwrap()
            .is_none()
    );
    let result = sass_completion_source()(&state, at, false)
        .unwrap()
        .unwrap();
    assert_eq!(result.from, 19);
    assert_eq!(
        result.options[0].label,
        "$Tone".encode_utf16().collect::<Vec<_>>()
    );
}
