use std::{
    future::{Future, ready},
    ops::Range,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, ConfigurationError, EditError, EditorState, Extension,
    LINE_SEPARATOR, StateField, Text, Transaction,
    language::{
        HighlightSpan, HighlightTag, IndentOptions, LanguageData, get_indentation,
        lezer::{INDENT, LrIndentStrategy, ParseError, style_tags},
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeLoad, MarkdownCodeParser, MarkdownCodeSelection,
            MarkdownNodeKind, MarkdownParserConfig, markdown_snapshot, markdown_with_parser,
            plan_markdown_refresh,
        },
        yaml::frontmatter_language::{YamlFrontmatterDocument, YamlFrontmatterLanguage},
    },
    language_data::{
        LANGUAGES, LanguageDescription, LoadInvocation, LoadSource, NativeLanguage, NativeSyntax,
        cpp_language, go_language, lezer_language, rust_language, xml_language,
    },
};
use serde_json::{Value, json};

static LEZER_DESCRIPTION: LanguageDescription = LanguageDescription {
    name: "Lezer grammar",
    aliases: &["lezer"],
    extensions: &["grammar"],
    filename: None,
    source: LoadSource {
        module: "@codemirror/lang-lezer",
        export: "lezer",
        invocation: LoadInvocation::Call,
    },
};

fn cases(language: NativeLanguage) -> impl Iterator<Item = Value> {
    let rows = match language {
        NativeLanguage::Cpp => include_str!("../fixtures/cpp_mounted_line_policy.jsonl"),
        NativeLanguage::Go => include_str!("../fixtures/go_mounted_line_policy.jsonl"),
        NativeLanguage::LezerGrammar => include_str!("../fixtures/lezer_mounted_line_policy.jsonl"),
        NativeLanguage::Rust => include_str!("../fixtures/rust_mounted_line_policy.jsonl"),
        NativeLanguage::Xml => include_str!("../fixtures/xml_mounted_line_policy.jsonl"),
        _ => unreachable!(),
    };
    rows.lines().map(|line| serde_json::from_str(line).unwrap())
}

fn find_regions(language: NativeLanguage, state: &EditorState) -> Vec<Range<usize>> {
    match language {
        NativeLanguage::Cpp => cpp_language().find_regions(state),
        NativeLanguage::Go => go_language().find_regions(state),
        NativeLanguage::LezerGrammar => lezer_language().find_regions(state),
        NativeLanguage::Rust => rust_language().find_regions(state),
        NativeLanguage::Xml => xml_language().find_regions(state),
        _ => unreachable!(),
    }
}

enum Wrapper {
    Markdown(MarkdownCodeParser),
    Frontmatter(StateField<Option<YamlFrontmatterDocument>>),
}

fn install(language: NativeLanguage, mode: &str, strict: bool) -> (Extension, Wrapper) {
    let style_node = match language {
        NativeLanguage::Xml => "AttributeValue",
        NativeLanguage::LezerGrammar => "Literal",
        _ => "String",
    };
    let mut props = vec![style_tags([(style_node, vec![HighlightTag::new("atom")])]).unwrap()];
    let (code_parser, configured_body, code_info) = match language {
        NativeLanguage::Cpp => {
            let p = cpp_language()
                .configure(Some(strict), None)
                .with_node_props(&props);
            (
                MarkdownCodeParser::Cpp(p.clone()),
                YamlFrontmatterLanguage::with_cpp(p),
                "cpp-conf",
            )
        }
        NativeLanguage::Go => {
            let p = go_language()
                .configure(Some(strict), None)
                .with_node_props(&props);
            (
                MarkdownCodeParser::Go(p.clone()),
                YamlFrontmatterLanguage::with_go(p),
                "go-conf",
            )
        }
        NativeLanguage::LezerGrammar => {
            let body: LrIndentStrategy = Arc::new(|context| {
                let at = context.node().range().start;
                assert_eq!(context.state()?.text().slice(at..at + 1), Some("{"));
                Some(context.base_indent()? + 7)
            });
            props.push(INDENT.add(move |row| row.is("Body").then(|| Some(body.clone()))));
            let p = lezer_language()
                .configure(Some(strict), None)
                .with_node_props(&props);
            (
                MarkdownCodeParser::Lezer(p.clone()),
                YamlFrontmatterLanguage::with_lezer(p),
                "lezer-conf",
            )
        }
        NativeLanguage::Rust => {
            let block: LrIndentStrategy = Arc::new(|context| {
                let at = context.node().range().start;
                assert_eq!(context.state()?.text().slice(at..at + 1), Some("{"));
                Some(context.base_indent()? + 7)
            });
            props.push(INDENT.add(move |row| row.is("Block").then(|| Some(block.clone()))));
            let p = rust_language()
                .configure(Some(strict), None)
                .with_node_props(&props);
            (
                MarkdownCodeParser::Rust(p.clone()),
                YamlFrontmatterLanguage::with_rust(p),
                "rust-conf",
            )
        }
        NativeLanguage::Xml => {
            let element: LrIndentStrategy = Arc::new(|context| {
                let at = context.node().range().start;
                assert_eq!(context.state()?.text().slice(at..at + 1), Some("<"));
                Some(context.base_indent()? + 7)
            });
            props.push(INDENT.add(move |row| row.is("Element").then(|| Some(element.clone()))));
            let p = xml_language()
                .configure(Some(strict), None)
                .with_node_props(&props);
            (
                MarkdownCodeParser::Xml(p.clone()),
                YamlFrontmatterLanguage::with_xml(p),
                "xml-conf",
            )
        }
        _ => unreachable!(),
    };
    if mode.starts_with("yaml-") {
        let wrapper = if mode == "yaml-stock" {
            YamlFrontmatterLanguage::new(language)
        } else {
            configured_body
        };
        let field = wrapper.state_field(Extension::default());
        return (
            with_probe(language, field.extension()),
            Wrapper::Frontmatter(field),
        );
    }
    let mut config = MarkdownParserConfig::default();
    let expected = if mode == "markdown-stock" {
        config.code_languages = Some(if language == NativeLanguage::LezerGrammar {
            MarkdownCodeLanguages::Resolve(Arc::new(move |word| {
                (word == "lezer").then_some(language)
            }))
        } else {
            MarkdownCodeLanguages::Catalog(LANGUAGES.into())
        });
        MarkdownCodeParser::Native(language)
    } else {
        let named = mode == "markdown-named";
        let expected = code_parser.clone();
        config.code_languages = Some(MarkdownCodeLanguages::Configured {
            resolve: Arc::new(move |word| {
                (named && word == code_info).then(|| code_parser.clone())
            }),
            fallback: (!named).then(|| expected.clone()),
        });
        expected
    };
    (
        with_probe(language, markdown_with_parser(Default::default(), config)),
        Wrapper::Markdown(expected),
    )
}

fn with_probe(language: NativeLanguage, extension: Extension) -> Extension {
    let data = |probe: &'static str| LanguageData::default().with("probe", probe);
    let probe = match language {
        NativeLanguage::Cpp => cpp_language().data(data("cpp-body")),
        NativeLanguage::Go => go_language().data(data("go-body")),
        NativeLanguage::LezerGrammar => lezer_language().data(data("lezer-body")),
        NativeLanguage::Rust => rust_language().data(data("rust-body")),
        NativeLanguage::Xml => xml_language().data(data("xml-body")),
        _ => unreachable!(),
    };
    Extension::group([extension, probe])
}

fn check(
    language: NativeLanguage,
    state: &EditorState,
    wrapper: &Wrapper,
    expected: &Value,
    label: &str,
) {
    let regions: Vec<_> = find_regions(language, state)
        .into_iter()
        .map(|r| [r.start, r.end])
        .collect();
    assert_eq!(json!(regions), expected["regions"], "{label}: regions");
    let [start, end] = regions[0];
    let data = [0, start + 1].map(|at| {
        json!([
            at,
            match language {
                NativeLanguage::Cpp => cpp_language().is_active_at(state, at, Assoc::After),
                NativeLanguage::Go => go_language().is_active_at(state, at, Assoc::After),
                NativeLanguage::LezerGrammar =>
                    lezer_language().is_active_at(state, at, Assoc::After),
                NativeLanguage::Rust => rust_language().is_active_at(state, at, Assoc::After),
                NativeLanguage::Xml => xml_language().is_active_at(state, at, Assoc::After),
                _ => unreachable!(),
            },
            state.language_data_at::<&str>("probe", at, Assoc::After),
        ])
    });
    assert_eq!(json!(data), expected["data"], "{label}: data");
    let paint = |spans: &mut dyn Iterator<Item = HighlightSpan<'_>>| {
        let comment = if language == NativeLanguage::Xml {
            "blockComment"
        } else {
            "lineComment"
        };
        let watched = [comment, "atom", "string"].map(HighlightTag::new);
        spans
            .filter_map(|span| {
                let tag = watched.iter().find(|tag| span.tags.contains(tag))?;
                Some(json!([span.range.start, span.range.end, tag.name()]))
            })
            .collect::<Vec<_>>()
    };
    let spans = match wrapper {
        Wrapper::Markdown(parser) => {
            let snapshot = markdown_snapshot(state).unwrap();
            let NativeSyntax::Markdown(host) = snapshot.syntax() else {
                unreachable!()
            };
            let fence = host
                .root()
                .children()
                .find(|node| node.kind() == MarkdownNodeKind::FencedCode)
                .unwrap();
            assert!(
                snapshot.published_markdown_code_parser(&fence.range()) == Some(parser),
                "{label}: parser identity"
            );
            paint(&mut snapshot.highlights(start..end).unwrap().into_iter())
        }
        Wrapper::Frontmatter(field) => {
            let snapshot = state.context().field(field).unwrap().unwrap();
            let doc = snapshot.as_ref().as_ref().unwrap();
            assert_eq!(doc.body_range(), start..end, "{label}: body");
            assert!(matches!(
                (language, doc.body()),
                (NativeLanguage::Cpp, NativeSyntax::Cpp(_))
                    | (NativeLanguage::Go, NativeSyntax::Go(_))
                    | (NativeLanguage::LezerGrammar, NativeSyntax::LezerGrammar(_))
                    | (NativeLanguage::Rust, NativeSyntax::Rust(_))
                    | (NativeLanguage::Xml, NativeSyntax::Xml(_))
            ));
            paint(&mut doc.highlights(start..end).unwrap())
        }
    };
    assert_eq!(json!(spans), expected["paint"], "{label}: paint");
    if let Some(probes) = expected["indent"].as_array() {
        for probe in probes {
            let (at, expected): (usize, Option<usize>) =
                serde_json::from_value(probe.clone()).unwrap();
            assert_eq!(
                get_indentation(state, at, IndentOptions::default(), None).unwrap(),
                expected,
                "{label}: indentation at {at}"
            );
        }
    }
}

fn policy(value: Option<&str>) -> Extension {
    value.map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into()))
}

fn change(row: &Value) -> Transaction {
    let (from, to, insert): (usize, usize, String) = serde_json::from_value(row.clone()).unwrap();
    Transaction::new(ChangeSet::single(Change::new(from..to, insert)).unwrap())
}

fn open(
    language: NativeLanguage,
    source: &str,
    extension: Extension,
    separator: Option<&str>,
) -> EditorState {
    let extensions = Extension::group([extension, policy(separator)]);
    if language == NativeLanguage::LezerGrammar && separator == Some("\n") {
        let lines: Vec<_> = source.split('\n').collect();
        assert!(!source.contains("\r\n"), "structured Lezer fixture");
        EditorState::create_from_text(Text::from_lines(&lines), None, extensions).unwrap()
    } else {
        EditorState::with_extensions(source, extensions).unwrap()
    }
}

pub fn check_edits(language: NativeLanguage, prefix: &str) {
    for row in cases(language).filter(|row| row["name"].as_str().unwrap().starts_with(prefix)) {
        let mode = row["name"].as_str().unwrap();
        let separator = row["separator"].as_str();
        for strict in [false, true] {
            if strict && mode.ends_with("stock") {
                continue;
            }
            let label = format!("{mode} {separator:?} strict={strict}");
            let (extension, wrapper) = install(language, mode, strict);
            let mut state = open(
                language,
                row["source"].as_str().unwrap(),
                extension,
                separator,
            );
            let retained = state.clone();
            check(language, &state, &wrapper, &row["before"], &label);
            state.update(change(&row["edit"])).unwrap();
            assert_eq!(state.text().as_str(), row["edited"]);
            check(language, &state, &wrapper, &row["after"], &label);
            check(language, &retained, &wrapper, &row["before"], &label);
        }
    }
}

pub fn check_strict_errors(language: NativeLanguage) {
    for row in cases(language).filter(|row| row.get("malformed").is_some()) {
        let mode = row["name"].as_str().unwrap();
        let separator = row["separator"].as_str();
        let label = format!("{mode} {separator:?}");
        let (extension, wrapper) = install(language, mode, true);
        let source = row["source"].as_str().unwrap();
        let mut state = open(language, source, extension, separator);
        let malformed = &row["malformed"];
        let result = state.update(change(&malformed["edit"]));
        if let Some(at) = malformed["errorAt"].as_u64() {
            let Err(EditError::Configuration(ConfigurationError::StrictSyntax(
                ParseError::UnexpectedToken { offset, .. },
            ))) = result
            else {
                panic!("{label}: {result:?}")
            };
            assert_eq!(u64::try_from(offset).unwrap(), at, "{label}: error offset");
            assert_eq!(state.text().as_str(), source, "{label}: rejected edit");
            check(language, &state, &wrapper, &row["before"], &label);
        } else {
            result.unwrap_or_else(|error| panic!("{label}: {error:?}"));
            check(language, &state, &wrapper, &malformed["after"], &label);
        }
    }
}

pub fn check_deferred(language: NativeLanguage) {
    let row = cases(language)
        .find(|row| row.get("deferred").is_some())
        .unwrap();
    let source = row["source"].as_str().unwrap();
    let name = match language {
        NativeLanguage::Cpp => "cpp",
        NativeLanguage::Go => "go",
        NativeLanguage::LezerGrammar => "lezer",
        NativeLanguage::Rust => "rust",
        NativeLanguage::Xml => "xml",
        _ => unreachable!(),
    };
    let extension = if language == NativeLanguage::Rust {
        "rs"
    } else {
        name
    };
    let description = if language == NativeLanguage::LezerGrammar {
        &LEZER_DESCRIPTION
    } else {
        LanguageDescription::match_filename(LANGUAGES, &format!("example.{extension}")).unwrap()
    };
    let load = Arc::new(MarkdownCodeLoad::new(description, move |_| {
        ready(Ok(language.support()))
    }));
    let named = load.clone();
    let extension = with_probe(
        language,
        markdown_with_parser(
            Default::default(),
            MarkdownParserConfig {
                code_languages: Some(MarkdownCodeLanguages::Deferred {
                    resolve: Arc::new(move |word| {
                        (word == name).then(|| MarkdownCodeSelection::Load(named.clone()))
                    }),
                    fallback: None,
                }),
                ..Default::default()
            },
        ),
    );
    let mut state =
        EditorState::with_extensions(source, Extension::group([extension, policy(Some("||"))]))
            .unwrap();
    let retained = state.clone();
    let check_pending = |state: &EditorState| {
        let regions: Vec<_> = find_regions(language, state)
            .into_iter()
            .map(|r| [r.start, r.end])
            .collect();
        assert_eq!(json!(regions), row["deferred"]["pendingRegions"]);
    };
    check_pending(&state);
    assert!(plan_markdown_refresh(&state).unwrap().is_none());
    let mut attempt = load.pending_load().unwrap();
    assert!(matches!(
        Pin::new(&mut attempt).poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(_))
    ));
    check_pending(&state);
    state
        .update(plan_markdown_refresh(&state).unwrap().unwrap())
        .unwrap();
    assert_eq!(state.text(), retained.text());
    assert_eq!(state.selection(), retained.selection());
    assert!(plan_markdown_refresh(&state).unwrap().is_none());
    check(
        language,
        &state,
        &Wrapper::Markdown(MarkdownCodeParser::Native(language)),
        &row["deferred"]["ready"],
        "published deferred code",
    );
    check_pending(&retained);
}

pub fn check_reconfigure(language: NativeLanguage) {
    for mode in ["markdown-named", "yaml-configured"] {
        let row = |separator| {
            cases(language)
                .find(|row| row["name"] == mode && row["separator"].as_str() == separator)
                .unwrap()
        };
        let default = row(None);
        let explicit = row(Some("||"));
        let slot = Compartment::new();
        let source = default["source"].as_str().unwrap();
        let (extension, wrapper) = install(language, mode, true);
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([extension, slot.of(Extension::default())]),
        )
        .unwrap();
        let retained = state.clone();
        let configure =
            |separator| Transaction::default().with_effects([slot.reconfigure(policy(separator))]);
        state.update(configure(Some("||"))).unwrap();
        check(language, &state, &wrapper, &explicit["before"], mode);
        state.update(configure(None)).unwrap();
        assert_eq!(state.text().as_str(), source);
        check(language, &state, &wrapper, &default["before"], mode);
        check(language, &retained, &wrapper, &default["before"], mode);
    }
}
