use codemirror_languages::language::{
    UnitMountParser,
    angular::{angular_syntax_utf16, angular_utf16_with_html_base},
    css::{self, css_language},
    html::{HtmlRawBody, html_language, html_syntax_utf16},
    less::{self, less_language},
    lezer::SyntaxTree,
    markdown::{
        MarkdownUnitCodeParser as P, markdown_syntax_utf16,
        markdown_utf16_with_deferred_code_languages,
    },
    sass::{self, SassDialect, sass_language},
    vue::{vue_syntax_utf16, vue_utf16_with_html_base},
    yaml::frontmatter_language::utf16::{
        YamlUnitFrontmatterLanguage as Wrapper, yaml_frontmatter_syntax_utf16,
    },
};
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, TextInput,
};
use serde_json::{Value, json};
use std::sync::Arc;

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/stylesheet_physical.jsonl")
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
}
fn parser(name: &str, strict: bool) -> P {
    match name {
        "css" => P::Css(css_language().configure(None, Some(strict))),
        "less" => P::Less(less_language().configure(strict)),
        "sass" | "scss" => P::Sass(
            sass_language(if name == "sass" {
                SassDialect::Indented
            } else {
                SassDialect::Scss
            })
            .configure(None, Some(strict)),
        ),
        _ => unreachable!(),
    }
}
fn attach(p: P, host: &str) -> Extension {
    if matches!(host, "html" | "angular" | "vue") {
        let parser = match p {
            P::Css(l) => UnitMountParser::css(&l),
            P::Less(l) => UnitMountParser::less(&l),
            P::Sass(l) => UnitMountParser::sass(&l),
            _ => unreachable!(),
        };
        let base = html_language().with_raw_body_mount(HtmlRawBody::Style, |_| true, parser);
        return match host {
            "html" => base.utf16_extension(),
            "angular" => angular_utf16_with_html_base(&base, Extension::default()),
            _ => vue_utf16_with_html_base(&base, Extension::default()),
        };
    }
    if host == "markdown" {
        return markdown_utf16_with_deferred_code_languages(
            Default::default(),
            Arc::new(|_| None),
            Some(p),
        );
    }
    match p {
        P::Css(l) => {
            if host == "root" {
                l.utf16_extension()
            } else {
                Wrapper::with_css(l).extension()
            }
        }
        P::Less(l) => {
            if host == "root" {
                l.utf16_extension()
            } else {
                Wrapper::with_less(l).extension()
            }
        }
        P::Sass(l) => {
            if host == "root" {
                l.utf16_extension()
            } else {
                Wrapper::with_sass(l).extension()
            }
        }
        _ => unreachable!(),
    }
}
fn state(doc: &str, ext: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0),
        ext,
    )
    .unwrap()
}
fn tree<T>(s: &EditorState, f: impl FnOnce(usize, &SyntaxTree) -> T) -> T {
    if let Some(html) = html_syntax_utf16(s).unwrap() {
        let m = &html.mounts()[0];
        return f(m.range().start, m.tree());
    }
    if let Some(a) = angular_syntax_utf16(s).unwrap() {
        let m = &a.host().mounts()[0];
        return f(m.range().start, m.tree());
    }
    if let Some(v) = vue_syntax_utf16(s).unwrap() {
        let m = &v.host().mounts()[0];
        return f(m.range().start, m.tree());
    }
    if let Some(md) = markdown_syntax_utf16(s).unwrap() {
        let c = &md.code_overlays()[0];
        return f(c.included_ranges()[0].start, c.tree());
    }
    if let Some(y) = yaml_frontmatter_syntax_utf16(s).unwrap() {
        let c = y.body.as_ref().unwrap();
        return f(c.range.start, &c.tree);
    }
    if let Some(v) = css::css_syntax_utf16(s).unwrap() {
        return f(0, v.tree());
    }
    if let Some(v) = less::less_syntax_utf16(s).unwrap() {
        return f(0, v.tree());
    }
    f(0, sass::sass_syntax_utf16(s).unwrap().unwrap().tree())
}
fn hash(h: &mut u32, w: usize) {
    *h = (*h ^ w as u32).wrapping_mul(16777619);
}
fn observe(s: &EditorState, old: Option<&EditorState>) -> Value {
    tree(s, |at, t| {
        let mut named = 2166136261;
        let mut stack = vec![(0, t.root_at(at).unwrap())];
        while let Some((d, n)) = stack.pop() {
            for w in [d, n.term() as usize, n.range().start, n.range().end] {
                hash(&mut named, w);
            }
            stack.extend(n.children().rev().map(|c| (d + 1, c)));
        }
        let mut shape = 2166136261;
        let objects = t.raw().wast_objects().collect::<Vec<_>>();
        for o in &objects {
            for w in [
                o.depth(),
                o.term().map_or(usize::MAX, usize::from),
                o.range().start,
                o.range().end,
                o.context_hash() as usize,
            ] {
                hash(&mut shape, w);
            }
            for w in o.words().iter().flatten() {
                hash(&mut shape, *w as usize);
            }
        }
        let shares = old.map_or_else(Vec::new, |old| {
            tree(old, |_, t| {
                objects
                    .iter()
                    .enumerate()
                    .filter_map(|(i, o)| {
                        t.raw()
                            .wast_objects()
                            .position(|p| o.same_object(&p))
                            .map(|j| [i, j])
                    })
                    .collect()
            })
        });
        json!({"named":named,"shape":shape,"shares":shares})
    })
}

fn bundle(name: &str) -> Extension {
    match name {
        "css" => css::utf16::css_extension(),
        "less" => less::utf16::less_extension(),
        "scss" => sass::utf16::sass_extension(SassDialect::Scss),
        "sass" => sass::utf16::sass_extension(SassDialect::Indented),
        _ => unreachable!(),
    }
}

#[test]
fn package_exports_and_source_registration() {
    use codemirror_autocomplete::autocomplete::utf16::completion_sources_at;
    for row in rows().filter(|r| r["options"].is_array()) {
        let name = row["dialect"].as_str().unwrap();
        let kind = if name == "scss" { "sass" } else { name };
        let mut exports = vec![
            kind.to_string(),
            format!("{kind}Language"),
            format!("{kind}CompletionSource"),
        ];
        if kind == "css" {
            exports.push("defineCSSCompletionSource".into());
        }
        exports.sort();
        assert_eq!(json!(exports), row["options"]);
        assert_eq!(name != "sass", row["exported"]);
        let source = match kind {
            "css" => css::utf16::css_completion_source(),
            "less" => less::utf16::less_completion_source(),
            _ => sass::utf16::sass_completion_source(),
        };
        for (key, extension) in [
            ("bare", attach(parser(name, false), "root")),
            ("support", bundle(name)),
            ("double", Extension::group([bundle(name), bundle(name)])),
        ] {
            let s = state("a{}", extension);
            assert_eq!(
                json!(
                    completion_sources_at(&s, 1)
                        .unwrap()
                        .iter()
                        .map(|s| Arc::ptr_eq(s, source))
                        .collect::<Vec<_>>()
                ),
                row[key],
                "{name} {key}"
            );
        }
    }
}

#[test]
fn selection_adopts_private_ready_tree_without_changing_prior_snapshot() {
    for row in rows().filter(|r| r["private"] == true) {
        let name = row["dialect"].as_str().unwrap();
        let doc = (if name == "sass" {
            "a\n  z: 0\n"
        } else {
            "a{z:0}\n"
        })
        .repeat(1100);
        macro_rules! verify {
            ($l:expr,$worker:ty,$query:expr) => {{
                let s = state(&doc, $l.timed_viewport_extension_utf16(|| 0));
                let old = $query(&s).unwrap().unwrap();
                let ready = <$worker>::default()
                    .ensure(&s, s.text().len(), usize::MAX)
                    .unwrap()
                    .1
                    .unwrap();
                assert_eq!(json!(old.tree().root().range().end), row["published"]);
                assert_eq!(json!(ready.tree().root().range().end), row["ready"]);
                let selected = s
                    .update(
                        &ChangeSet::of(doc.len(), []).unwrap(),
                        Some(EditorSelection::single(1, 1)),
                    )
                    .unwrap()
                    .state;
                assert_eq!(
                    Arc::ptr_eq(&ready, &$query(&selected).unwrap().unwrap()),
                    row["adopted"]
                );
                assert_eq!(
                    Arc::ptr_eq(&old, &$query(&s).unwrap().unwrap()),
                    row["retained"]
                );
            }};
        }
        match name {
            "css" => verify!(css_language(), css::CssUnitViewport, css::css_syntax_utf16),
            "less" => verify!(
                less_language(),
                less::LessUnitViewport,
                less::less_syntax_utf16
            ),
            _ => verify!(
                sass_language(if name == "sass" {
                    SassDialect::Indented
                } else {
                    SassDialect::Scss
                }),
                sass::SassUnitViewport,
                sass::sass_syntax_utf16
            ),
        }
    }
}

fn check_mixed_worker(lang: &str, host: &str, doc: &str, row: &Value) {
    use codemirror_languages::language::{
        TemplateMixedParser, template_view_worker_utf16, template_viewport_extension_utf16,
    };
    use codemirror_state::utf16::{ChangeSpec, TransactionChanges, TransactionSpec};
    use codemirror_view::view::utf16::EditorView;
    let extension = template_viewport_extension_utf16(attach(parser(lang, false), host));
    let mut view = EditorView::new(state(doc, extension));
    let finish = |view: &mut EditorView| {
        let worker = template_view_worker_utf16();
        for _ in 0..128 {
            let Some(ticket) = worker.pending(view).unwrap() else {
                break;
            };
            worker.run(view, &ticket, 512, ()).unwrap();
        }
        assert_eq!(
            TemplateMixedParser::published_to_utf16(view.state()).unwrap(),
            Some(view.state().text().len())
        );
    };
    assert!(
        TemplateMixedParser::published_to_utf16(view.state())
            .unwrap()
            .unwrap_or(0)
            < doc.len()
    );
    finish(&mut view);
    let before = view.state().clone();
    assert_eq!(
        observe(&before, None),
        row["before"],
        "{lang} {host} installed worker"
    );
    let at = doc.rfind("red").unwrap();
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
            range: at..at + 3,
            insert: TextInput::Units(&[98, 108, 117, 101]),
        }])),
        ..Default::default()
    }])
    .unwrap();
    finish(&mut view);
    assert_eq!(
        observe(view.state(), Some(&before)),
        row["warm"],
        "{lang} {host} warm worker"
    );
}

#[test]
fn root_and_mounted_edits_share_pinned_objects() {
    for row in rows().filter(|r| r["host"].is_string()) {
        let lang = row["dialect"].as_str().unwrap();
        let host = row["host"].as_str().unwrap();
        let part = row["part"].as_str().unwrap();
        let count = row["count"].as_u64().unwrap() as usize;
        let body = format!(
            "/*{}*/\n{}{}",
            "q".repeat(if count == 3 { 20 } else { 1120 }),
            (part.to_string() + "\n").repeat(count),
            if lang == "sass" {
                "b\n  color: red"
            } else {
                "b{color:red}"
            }
        );
        let doc = match host {
            "root" => body,
            "markdown" => format!("intro\n> ```probe\n> {}\n> ```", body.replace('\n', "\n> ")),
            "frontmatter" => format!("---\nx: y\n---\n{body}"),
            _ => format!("<style>{body}</style>"),
        };
        if matches!(host, "angular" | "vue") && count == 600 {
            check_mixed_worker(lang, host, &doc, &row);
        }
        if let Some(partial) = row.get("partial") {
            let input = doc.replacen('0', "]", 1);
            macro_rules! staged {
                ($l:expr,$worker:ty) => {{
                    let start = state(&input, $l.timed_viewport_extension_utf16(|| 0));
                    assert_eq!(
                        observe(&start, None),
                        partial["start"],
                        "{lang} repaired partial"
                    );
                    let full = <$worker>::default()
                        .force(&start, input.len(), usize::MAX)
                        .unwrap()
                        .unwrap()
                        .state;
                    assert_eq!(
                        observe(&full, Some(&start)),
                        partial["ready"],
                        "{lang} resumed repaired partial"
                    );
                }};
            }
            match lang {
                "css" => staged!(css_language(), css::CssUnitViewport),
                "less" => staged!(less_language(), less::LessUnitViewport),
                _ => staged!(
                    sass_language(if lang == "sass" {
                        SassDialect::Indented
                    } else {
                        SassDialect::Scss
                    }),
                    sass::SassUnitViewport
                ),
            }
        }
        for strict in [false, true] {
            let ext = attach(parser(lang, strict), host);
            let start = state(&doc, ext.clone());
            let at = doc.rfind("red").unwrap();
            let changes = ChangeSet::of(
                start.text().len(),
                [Change::new(
                    at..at + 3,
                    start.to_text(&[98, 108, 117, 101]).unwrap(),
                )],
            )
            .unwrap();
            let warm = start.update(&changes, None).unwrap().state;
            let cold = state(&doc.replace("red", "blue"), ext);
            let (pos, len, insert): (usize, usize, String) =
                serde_json::from_value(row["mid"].clone()).unwrap();
            let shift = ChangeSet::of(
                doc.len(),
                [Change::new(
                    pos..pos + len,
                    start
                        .to_text(&insert.encode_utf16().collect::<Vec<_>>())
                        .unwrap(),
                )],
            )
            .unwrap();
            let shifted = start.update(&shift, None).unwrap().state;
            assert_eq!(
                observe(&shifted, Some(&start)),
                row["shifted"],
                "{lang} {host} {count} strict={strict} shifted"
            );
            let bad = ChangeSet::of(
                doc.len(),
                [Change::new(at..at + 3, start.to_text(&[93]).unwrap())],
            )
            .unwrap();
            if strict {
                match start.update(&bad, None) {
                    Err(codemirror_state::EditError::Configuration(
                        codemirror_state::ConfigurationError::StrictSyntax(
                            codemirror_syntax::ParseError::UnexpectedToken { offset, .. },
                        ),
                    )) => assert_eq!(json!(offset), row["offset"]),
                    _ => panic!(
                        "{lang} {host}: strict parser accepted invalid tail or did not return the parse offset"
                    ),
                }
            } else {
                let recovered = start.update(&bad, None).unwrap().state;
                let restore = ChangeSet::of(
                    recovered.text().len(),
                    [Change::new(
                        at..at + 1,
                        recovered.to_text(&[114, 101, 100]).unwrap(),
                    )],
                )
                .unwrap();
                let fixed = recovered.update(&restore, None).unwrap().state;
                assert_eq!(
                    observe(&fixed, Some(&recovered)),
                    row["fixed"],
                    "{lang} {host} {count} repair donor"
                );
                let actual = observe(&recovered, Some(&start));
                assert_eq!(actual, row["recovered"], "{lang} {host} {count} recovered");
            }
            for (phase, s, old) in [
                ("before", &start, None),
                ("warm", &warm, Some(&start)),
                ("cold", &cold, Some(&start)),
            ] {
                assert_eq!(
                    observe(s, old),
                    row[phase],
                    "{lang} {host} {count} strict={strict} {phase}"
                );
            }
        }
    }
}
