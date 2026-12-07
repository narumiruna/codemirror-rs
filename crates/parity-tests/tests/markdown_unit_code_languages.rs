use std::{
    ops::Range,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, LanguageData,
    autocomplete::utf16::completion_sources_at,
    language::{
        css::{CssLanguage, CssTop, css_language, css_syntax_utf16},
        html::html_language,
        javascript::{
            JavascriptLanguage, JavascriptOptions, javascript_language, javascript_syntax_utf16,
        },
        json::json_syntax_utf16,
        lezer::{NodeProp, ParseError, SyntaxNode, unit_highlight_snapshot},
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser,
            MarkdownUnitCodeResolver, MarkdownUnitSyntax, commonmark_utf16_extension,
            markdown_syntax_utf16, markdown_utf16_extension,
            markdown_utf16_with_code_language_resolver, markdown_utf16_with_code_languages,
        },
        utf16::{
            BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
        },
    },
    language_data::{JsonLanguage, json_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateField,
        StateFieldOptions, Text, TextInput, TransactionChanges, TransactionSpec,
        commands::CommentTokens,
    },
};
use serde_json::{Value, json};

use MarkdownUnitCodeParser::{Css, Javascript, Json};

const REPLAY: &str = include_str!("fixtures/markdown_unit_code_languages.jsonl");

fn bounds(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn stored(lines: &[Vec<u16>]) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn extension(code: MarkdownUnitCodeConfig) -> Extension {
    markdown_utf16_with_code_languages(MarkdownConfig::default(), code)
}

type Calls = Arc<Mutex<Vec<Vec<u16>>>>;

fn callback_extension(code: MarkdownUnitCodeConfig, calls: &Calls) -> Extension {
    let calls = calls.clone();
    markdown_utf16_with_code_language_resolver(
        MarkdownConfig::default(),
        Arc::new(move |word| {
            calls.lock().unwrap().push(word.to_vec());
            code.code_languages
                .iter()
                .find_map(|(key, parser)| (key == word).then(|| parser.clone()))
        }),
        code.default_code_language,
    )
}

fn script() -> &'static JavascriptLanguage {
    javascript_language(JavascriptOptions::default())
}

struct Parsers {
    sheet: CssLanguage,
    styles: CssLanguage,
    script: JavascriptLanguage,
    typescript: JavascriptLanguage,
    tsx: JavascriptLanguage,
    json: JsonLanguage,
    marker: NodeProp<&'static str>,
}

impl Parsers {
    fn new() -> Self {
        let marker = NodeProp::new();
        let prop = |top, name| marker.add(move |row| (row.name() == top).then_some(name));
        Self {
            sheet: css_language().with_node_props(&[prop("StyleSheet", "sheet")]),
            styles: css_language()
                .configure(Some(CssTop::Styles), None)
                .with_node_props(&[prop("Styles", "styles")]),
            script: script().with_node_props(&[prop("Script", "script")]),
            typescript: javascript_language(JavascriptOptions {
                typescript: true,
                jsx: false,
            })
            .with_node_props(&[prop("Script", "ts")]),
            tsx: javascript_language(JavascriptOptions {
                typescript: true,
                jsx: true,
            })
            .with_node_props(&[prop("Script", "tsx")]),
            json: json_language().with_node_props(&[prop("JsonText", "json")]),
            marker,
        }
    }

    fn config(&self, name: &str) -> MarkdownUnitCodeConfig {
        let rules = match name {
            "single" => vec![("js", Javascript(self.script.clone()))],
            "rules" | "mixed" => vec![
                ("css", Css(self.sheet.clone())),
                ("decl", Css(self.styles.clone())),
                ("js", Javascript(self.script.clone())),
                ("js", Json(self.json.clone())),
                ("ts", Javascript(self.typescript.clone())),
                ("tsx", Javascript(self.tsx.clone())),
                ("json", Json(self.json.clone())),
                ("💡", Javascript(self.script.clone())),
                ("js\u{85}tail", Javascript(self.script.clone())),
                ("", Json(self.json.clone())),
            ],
            "fallback" | "fallback-css" | "fallback-js" => vec![],
            _ => panic!("unknown configuration {name}"),
        };
        let mut rules: Vec<_> = rules
            .into_iter()
            .map(|(word, parser)| (word.encode_utf16().collect(), parser))
            .collect();
        if matches!(name, "rules" | "mixed") {
            rules.push((vec![0xd800], Json(self.json.clone())));
        }
        MarkdownUnitCodeConfig {
            code_languages: rules.into(),
            default_code_language: match name {
                "mixed" | "fallback" => Some(Json(self.json.clone())),
                "fallback-css" => Some(Css(self.sheet.clone())),
                "fallback-js" => Some(Javascript(self.script.clone())),
                _ => None,
            },
        }
    }
}

fn editor(doc: &Text, extension: Extension) -> Result<EditorState, EditError> {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        Extension::group([
            extension,
            css_language().utf16_data(LanguageData::default().with("codeProbe", "C")),
            script().utf16_data(LanguageData::default().with("codeProbe", "J")),
            json_language().utf16_data(LanguageData::default().with("codeProbe", "N")),
            html_language().utf16_data(LanguageData::default().with("codeProbe", "H")),
        ]),
    )
}

fn assert_strict_error(error: EditError, expected: usize) {
    match error {
        EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset, .. },
        )) => assert_eq!(offset, expected),
        other => panic!("expected a strict syntax error at {expected}, got {other:?}"),
    }
}

fn node_rows(node: SyntaxNode<'_>, depth: usize, rows: &mut Vec<Value>) {
    let range = node.range();
    rows.push(json!([depth, node.name(), range.start, range.end]));
    for child in node.children() {
        node_rows(child, depth + 1, rows);
    }
}

#[test]
fn replays_pinned_markdown_configured_code_languages() {
    replay(false);
}

#[test]
fn replays_pinned_markdown_code_language_callback() {
    replay(true);
}

fn replay(callback: bool) {
    let mut rows = REPLAY
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in [
        "@codemirror/lang-markdown",
        "@lezer/markdown",
        "@codemirror/lang-css",
        "@lezer/css",
        "@codemirror/lang-javascript",
        "@lezer/javascript",
        "@codemirror/lang-json",
        "@lezer/json",
    ] {
        assert!(packages.iter().any(|package| package["name"] == name));
    }
    for package in packages {
        let pin = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|table| manifest[table].as_array().unwrap())
            .find(|pin| pin["name"] == package["name"])
            .unwrap();
        for key in ["name", "version", "integrity", "commit"] {
            assert_eq!(package[key], pin[key]);
        }
    }

    let parsers = Parsers::new();
    for row in rows.filter(|row| row.get("lifecycle").is_none()) {
        let doc = stored(&serde_json::from_value::<Vec<Vec<u16>>>(row["lines"].clone()).unwrap());
        for variant in row["variants"].as_array().unwrap() {
            let name = variant["config"].as_str().unwrap();
            let calls = Calls::default();
            let install = match name {
                "bare" => commonmark_utf16_extension(),
                "default" => markdown_utf16_extension(),
                "single" | "rules" | "mixed" if callback => {
                    callback_extension(parsers.config(name), &calls)
                }
                name => extension(parsers.config(name)),
            };
            let label = format!("{} {name}", row["name"]);
            let state = editor(&doc, install).unwrap_or_else(|err| panic!("{label}: {err:?}"));
            let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
            assert_eq!(state.text().to_lines(), doc.to_lines());
            assert!(css_syntax_utf16(&state).unwrap().is_none());
            assert!(javascript_syntax_utf16(&state).unwrap().is_none());
            assert!(json_syntax_utf16(&state).unwrap().is_none());
            let paint = unit_highlight_snapshot(&state).unwrap().unwrap();
            let overlays: Vec<_> = syntax.code_overlays().iter().map(|overlay| {
                let root = overlay.root_in_source();
                let mut nodes = Vec::new();
                node_rows(root, 0, &mut nodes);
                let ranges = overlay.included_ranges();
                for part in ranges {
                    assert_eq!(paint.highlight_context(part.clone()), overlay.tree().highlight_context());
                }
                for pair in ranges.windows(2).filter(|rs| rs[0].end < rs[1].start) {
                    assert_ne!(paint.highlight_context(pair[0].end..pair[1].start), overlay.tree().highlight_context());
                    assert!(paint.highlight_context(pair[0].end - 1..pair[1].start + 1).is_none());
                }
                json!({"kind": overlay.host_kind().name(), "host": bounds(overlay.host_range()),
                    "ranges": ranges.iter().cloned().map(bounds).collect::<Vec<_>>(), "nodes": nodes,
                    "marker": root.node_type().unwrap().prop(&parsers.marker)})
            }).collect();
            assert_eq!(json!(overlays), variant["overlays"], "{label} overlays");
            let regions = [
                css_language().find_regions_utf16(&state).unwrap(),
                script().find_regions_utf16(&state).unwrap(),
                json_language().find_regions_utf16(&state).unwrap(),
                html_language().find_regions_utf16(&state).unwrap(),
            ];
            assert_eq!(
                json!(regions.map(|list| list.into_iter().map(bounds).collect::<Vec<_>>())),
                variant["regions"],
                "{label} regions"
            );
            let mut active = variant["active"].as_str().unwrap().chars();
            let mut jsx = Vec::new();
            for at in 0..=doc.len() {
                for side in [Assoc::Before, Assoc::After] {
                    let expected = active.next().unwrap();
                    for (key, present) in [
                        (
                            'C',
                            css_language().is_active_at_utf16(&state, at, side).unwrap(),
                        ),
                        ('J', script().is_active_at_utf16(&state, at, side).unwrap()),
                        (
                            'N',
                            json_language()
                                .is_active_at_utf16(&state, at, side)
                                .unwrap(),
                        ),
                        (
                            'H',
                            html_language()
                                .is_active_at_utf16(&state, at, side)
                                .unwrap(),
                        ),
                    ] {
                        assert_eq!(present, expected == key, "{label} {at} {side:?} {key}");
                    }
                    let metadata = state
                        .language_data_at::<&str>("codeProbe", at, side)
                        .unwrap()
                        .concat();
                    assert_eq!(
                        metadata,
                        if expected == '-' {
                            String::new()
                        } else {
                            expected.to_string()
                        },
                        "{label} metadata {at} {side:?}"
                    );
                    assert_eq!(syntax.json_overlay_at(at, side).is_some(), expected == 'N');
                    let tokens = state
                        .language_data_at::<CommentTokens>("commentTokens", at, side)
                        .unwrap();
                    if tokens
                        .first()
                        .and_then(|first| first.block.as_ref())
                        .is_some_and(|(open, _)| open == &[123, 47, 42])
                    {
                        jsx.push(json!([at, if side == Assoc::Before { -1 } else { 1 }]));
                    }
                }
            }
            assert!(active.next().is_none());
            assert_eq!(json!(jsx), variant["jsx"], "{label} JSX comment scopes");
            let neutral = variant["neutral"].as_str().unwrap();
            assert_eq!(neutral.len(), doc.len() + 1);
            let mut jsx = Vec::new();
            for (at, expected) in neutral.chars().enumerate() {
                let metadata = state
                    .language_data_at_with_side::<&str>("codeProbe", at, 0.0)
                    .unwrap()
                    .concat();
                assert_eq!(
                    metadata,
                    if expected == '-' {
                        String::new()
                    } else {
                        expected.to_string()
                    },
                    "{label} neutral metadata {at}"
                );
                let comments = state
                    .language_data_at_with_side::<CommentTokens>("commentTokens", at, 0.0)
                    .unwrap();
                if comments
                    .first()
                    .and_then(|row| row.block.as_ref())
                    .is_some_and(|(open, _)| open == &[123, 47, 42])
                {
                    jsx.push(at);
                }
            }
            assert_eq!(
                json!(jsx),
                variant["neutralJsx"],
                "{label} neutral JSX comment scopes"
            );
            for query in variant["completion"].as_array().unwrap() {
                let at = query["at"].as_u64().unwrap() as usize;
                let sources = completion_sources_at(&state, at).unwrap();
                let expected = query["results"].as_array().unwrap();
                assert_eq!(
                    sources.len(),
                    expected.len(),
                    "{label} completion sources at {at}"
                );
                for (index, (source, expected)) in sources.iter().zip(expected).enumerate() {
                    let got = source(&state, at, true).unwrap().map(|result| {
                        let options = result
                            .options
                            .iter()
                            .map(|item| {
                                json!([
                                    item.label,
                                    item.kind
                                        .as_ref()
                                        .map(|kind| String::from_utf16(kind).unwrap())
                                ])
                            })
                            .collect::<Vec<_>>();
                        json!({"from": result.from, "to": result.to, "options": options})
                    });
                    assert_eq!(
                        &json!(got),
                        expected,
                        "{label} completion source {index} at {at}"
                    );
                }
            }
            let probes = variant["services"].as_array().unwrap();
            if !probes.is_empty() {
                let mut tags: Vec<(usize, usize, String)> = Vec::new();
                for span in paint.highlights(0..doc.len()).unwrap() {
                    let names = span
                        .tags
                        .iter()
                        .map(|tag| {
                            let mut name = tag.name().to_owned();
                            for modifier in tag.modifiers() {
                                name.push_str(&format!(".{modifier:?}").to_ascii_lowercase());
                            }
                            name
                        })
                        .collect::<Vec<_>>()
                        .join(" ");
                    if let Some(last) = tags
                        .last_mut()
                        .filter(|last| last.1 == span.range.start && last.2 == names)
                    {
                        last.1 = span.range.end;
                    } else {
                        tags.push((span.range.start, span.range.end, names));
                    }
                }
                assert_eq!(json!(tags), variant["highlights"], "{label} highlights");
            }
            let indent = IndentContext::new(&state, IndentOptions::default()).unwrap();
            for probe in probes {
                let at = probe["at"].as_u64().unwrap() as usize;
                let line = doc
                    .line(probe["line"].as_u64().unwrap() as usize)
                    .unwrap()
                    .range;
                let side = if probe["side"] == -1 {
                    Assoc::Before
                } else {
                    Assoc::After
                };
                let bracket = match_brackets(&state, at, side, BracketConfig::default())
                    .unwrap()
                    .map(|found| {
                        json!([bounds(found.start), found.end.map(bounds), found.matched])
                    });
                assert_eq!(json!(bracket), probe["bracket"], "{label} bracket at {at}");
                assert_eq!(
                    json!(get_indentation(&indent, at).unwrap()),
                    probe["indent"],
                    "{label} indent at {at}"
                );
                assert_eq!(
                    json!(foldable(&state, line).map(bounds)),
                    probe["fold"],
                    "{label} fold at {at}"
                );
            }
            if callback {
                assert_eq!(
                    json!(*calls.lock().unwrap()),
                    variant["calls"],
                    "{label} calls"
                );
            }
        }
        if let Some(key) = row["strict"].as_str() {
            let mut config = parsers.config("mixed");
            let strict = match key {
                "css" => Css(parsers.sheet.configure(None, Some(true))),
                "js" => Javascript(parsers.script.configure(Some(true), None)),
                "json" => Json(parsers.json.configure(Some(true), None)),
                _ => panic!("unknown strict language {key}"),
            };
            let mut rules = config.code_languages.to_vec();
            rules.insert(0, (key.encode_utf16().collect(), strict));
            config.code_languages = rules.into();
            let calls = Calls::default();
            let install = if callback {
                callback_extension(config, &calls)
            } else {
                extension(config)
            };
            let error = editor(&doc, install).expect_err("strict parser must reject the document");
            assert_strict_error(error, row["strictError"].as_u64().unwrap() as usize);
            if callback {
                assert_eq!(
                    *calls.lock().unwrap(),
                    [key.encode_utf16().collect::<Vec<_>>()]
                );
            }
        }
    }
}

#[test]
fn code_language_callback_lifecycle() {
    let row: Value = serde_json::from_str(REPLAY.lines().last().unwrap()).unwrap();
    let doc = stored(&serde_json::from_value::<Vec<Vec<u16>>>(row["lines"].clone()).unwrap());
    let parsers = Parsers::new();
    let calls = Calls::default();
    let trace = calls.clone();
    let sheet = parsers.sheet.clone();
    let script = parsers.script.clone();
    let resolve: Arc<MarkdownUnitCodeResolver> = Arc::new(move |word| {
        trace.lock().unwrap().push(word.to_vec());
        if word.iter().copied().eq("css".encode_utf16()) {
            Some(Css(sheet.clone()))
        } else if word.iter().copied().eq("js".encode_utf16()) {
            Some(Javascript(script.clone()))
        } else {
            None
        }
    });
    let trace = calls.clone();
    let decline: Arc<MarkdownUnitCodeResolver> = Arc::new(move |word| {
        trace.lock().unwrap().push(word.to_vec());
        None
    });
    let accepted = Arc::new(Mutex::new(None));
    let hook = accepted.clone();
    let observer = StateField::define(
        |_| Ok(()),
        |_, _| Ok(()),
        StateFieldOptions::default().after_update(move |_, _, _, state| {
            let syntax = markdown_syntax_utf16(state)?.unwrap();
            assert!(hook.lock().unwrap().replace(syntax).is_none());
            Ok(())
        }),
    );
    let slot = Compartment::new();
    let default = Some(Json(parsers.json.clone()));
    let setup = markdown_utf16_with_code_language_resolver(
        MarkdownConfig::default(),
        resolve.clone(),
        default.clone(),
    );
    let mut state = editor(&doc, Extension::group([slot.of(setup), (&observer).into()])).unwrap();
    let markers = |syntax: &MarkdownUnitSyntax| {
        syntax
            .code_overlays()
            .iter()
            .map(|overlay| {
                *overlay
                    .tree()
                    .root()
                    .node_type()
                    .unwrap()
                    .prop(&parsers.marker)
                    .unwrap()
            })
            .collect::<Vec<_>>()
    };
    let check = |name: &str,
                 syntax: &Arc<MarkdownUnitSyntax>,
                 previous: Option<&Arc<MarkdownUnitSyntax>>| {
        let calls = std::mem::take(&mut *calls.lock().unwrap());
        assert_eq!(
            json!({"calls": calls, "same": previous.is_some_and(|prev| Arc::ptr_eq(syntax, prev)), "markers": markers(syntax)}),
            row["lifecycle"][name],
            "{name}"
        );
    };
    let original = markdown_syntax_utf16(&state).unwrap().unwrap();
    check("initial", &original, None);
    assert!(accepted.lock().unwrap().is_none());
    let step = |state: &EditorState, name, spec: TransactionSpec<'_>| {
        let previous = markdown_syntax_utf16(state).unwrap().unwrap();
        let candidate = state.prepare_transaction(&[spec]).unwrap();
        candidate.new_doc().unwrap();
        assert!(calls.lock().unwrap().is_empty());
        let syntax = markdown_syntax_utf16(candidate.state().unwrap())
            .unwrap()
            .unwrap();
        check(name, &syntax, Some(&previous));
        assert!(accepted.lock().unwrap().is_none());
        let next = candidate.apply().unwrap().state;
        assert!(Arc::ptr_eq(
            &syntax,
            &accepted.lock().unwrap().take().unwrap()
        ));
        assert!(Arc::ptr_eq(
            &syntax,
            &markdown_syntax_utf16(&next).unwrap().unwrap()
        ));
        assert!(calls.lock().unwrap().is_empty());
        next
    };
    state = step(
        &state,
        "selection",
        TransactionSpec {
            selection: Some(&EditorSelection::single(1, 1)),
            ..Default::default()
        },
    );
    let same = markdown_utf16_with_code_language_resolver(
        MarkdownConfig {
            add_keymap: false,
            ..Default::default()
        },
        resolve,
        default.clone(),
    );
    state = step(
        &state,
        "same",
        TransactionSpec {
            effects: &[slot.reconfigure(same)],
            ..Default::default()
        },
    );
    let changes = row["changes"].as_array().unwrap().iter().map(|spec| {
        let index = |name: &str| spec[name].as_u64().unwrap() as usize;
        let insert = spec["insert"].as_str().unwrap().encode_utf16().collect();
        Change::new(index("from")..index("to"), stored(&[insert]))
    });
    let change = ChangeSet::of(doc.len(), changes).unwrap();
    let edit = TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&change)),
        ..Default::default()
    };
    let discarded = state.prepare_transaction(&[edit]).unwrap();
    check(
        "edit",
        &markdown_syntax_utf16(discarded.state().unwrap())
            .unwrap()
            .unwrap(),
        Some(&original),
    );
    drop(discarded);
    assert!(accepted.lock().unwrap().is_none());
    assert!(Arc::ptr_eq(
        &original,
        &markdown_syntax_utf16(&state).unwrap().unwrap()
    ));
    state = step(&state, "edit", edit);
    let edited = markdown_syntax_utf16(&state).unwrap().unwrap();
    let replace = markdown_utf16_with_code_language_resolver(
        MarkdownConfig::default(),
        decline.clone(),
        default,
    );
    state = step(
        &state,
        "replace",
        TransactionSpec {
            effects: &[slot.reconfigure(replace)],
            ..Default::default()
        },
    );
    let fallback = markdown_utf16_with_code_language_resolver(
        MarkdownConfig::default(),
        decline,
        Some(Css(parsers.styles.clone())),
    );
    step(
        &state,
        "fallback",
        TransactionSpec {
            effects: &[slot.reconfigure(fallback)],
            ..Default::default()
        },
    );
    assert_eq!(
        json!([markers(&original), markers(&edited)]),
        row["retained"]
    );
    assert!(calls.lock().unwrap().is_empty());
}

#[test]
fn strict_edit_keeps_previous_snapshot_and_permissive_handles_accept_it() {
    let parsers = Parsers::new();
    let mut config = parsers.config("mixed");
    let mut rules = config.code_languages.to_vec();
    rules[2].1 = Javascript(parsers.script.configure(Some(true), None));
    config.code_languages = rules.into();
    let doc = stored(
        &[
            "```js",
            "let n = 1;",
            "```",
            "",
            "```css",
            "a {}",
            "```",
            "",
            "    []",
        ]
        .map(|line| line.encode_utf16().collect()),
    );
    let slot = Compartment::new();
    let state = editor(&doc, slot.of(extension(config.clone()))).unwrap();
    let original = markdown_syntax_utf16(&state).unwrap().unwrap();
    assert_eq!(original.code_overlays().len(), 3);
    let reconfigure = |state: &EditorState, install: Extension| {
        state
            .prepare_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(install)],
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state
    };
    let same = reconfigure(
        &state,
        markdown_utf16_with_code_languages(
            MarkdownConfig {
                add_keymap: false,
                ..Default::default()
            },
            config.clone(),
        ),
    );
    assert!(Arc::ptr_eq(
        &original,
        &markdown_syntax_utf16(&same).unwrap().unwrap()
    ));

    let change = ChangeSet::of(
        doc.len(),
        [Change::new(
            doc.line(2).unwrap().range,
            stored(&["let = ;".encode_utf16().collect()]),
        )],
    )
    .unwrap();
    let error = same
        .update(&change, None)
        .expect_err("strict edit must fail");
    assert_strict_error(error, doc.line(2).unwrap().range.start + 4);
    assert_eq!(same.text(), &doc);
    assert!(Arc::ptr_eq(
        &original,
        &markdown_syntax_utf16(&same).unwrap().unwrap()
    ));

    let recovered = reconfigure(&same, extension(parsers.config("mixed")));
    let edited = recovered.update(&change, None).unwrap().state;
    let after = markdown_syntax_utf16(&edited).unwrap().unwrap();
    assert!(!Arc::ptr_eq(&original, &after));
    assert_eq!(after.root().range(), 0..edited.text().len());
    assert_eq!(after.code_overlays().len(), 3);
    assert_eq!(
        script().find_regions_utf16(&edited).unwrap(),
        vec![edited.text().line(2).unwrap().range]
    );
    assert_eq!(
        css_language().find_regions_utf16(&edited).unwrap(),
        vec![edited.text().line(6).unwrap().range]
    );
    assert_eq!(
        json_language().find_regions_utf16(&edited).unwrap().len(),
        1
    );

    let default = reconfigure(&edited, markdown_utf16_extension());
    assert!(
        markdown_syntax_utf16(&default)
            .unwrap()
            .unwrap()
            .code_overlays()
            .is_empty()
    );
}
