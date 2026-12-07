use codemirror_languages::{
    language::{
        lezer::SyntaxTree,
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser as P,
            markdown_syntax_utf16, markdown_utf16_with_code_languages,
        },
        yaml::frontmatter_language::utf16::{
            YamlUnitFrontmatterLanguage as Wrapper, yaml_frontmatter_syntax_utf16,
        },
    },
    language_data::{rust_language, wast_language, xml_language},
};
use codemirror_state::{
    Assoc,
    utf16::{Change, ChangeSet, EditorSelection, EditorState, Extension, TextInput},
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn attach(lang: &str, host: &str, strict: bool) -> Extension {
    let p = match lang {
        "rust" => P::Rust(rust_language().configure(Some(strict), None)),
        "xml" => P::Xml(xml_language().configure(Some(strict), None)),
        "wast" => P::Wast(wast_language().configure(Some(strict), None)),
        _ => unreachable!(),
    };
    if host == "markdown" {
        return markdown_utf16_with_code_languages(
            MarkdownConfig::default(),
            MarkdownUnitCodeConfig {
                default_code_language: Some(p),
                ..Default::default()
            },
        );
    }
    match p {
        P::Rust(p) => Wrapper::with_rust(p),
        P::Xml(p) => Wrapper::with_xml(p),
        P::Wast(p) => Wrapper::with_wast(p),
        _ => unreachable!(),
    }
    .extension()
}

fn state(doc: &str, ext: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0),
        ext,
    )
    .unwrap()
}
fn mount<R>(s: &EditorState, f: impl FnOnce(usize, &SyntaxTree) -> R) -> R {
    if let Some(md) = markdown_syntax_utf16(s).unwrap() {
        let code = &md.code_overlays()[0];
        f(code.included_ranges()[0].start, code.tree())
    } else {
        let wrapper = yaml_frontmatter_syntax_utf16(s).unwrap().unwrap();
        let body = wrapper.body.as_ref().unwrap();
        f(body.range.start, &body.tree)
    }
}
fn hash(h: &mut u32, w: u32) {
    *h = (*h ^ w).wrapping_mul(16777619);
}
fn observe(
    start: usize,
    tree: &SyntaxTree,
    previous: Option<&EditorState>,
    buffers: &std::collections::HashMap<Vec<u16>, usize>,
) -> Value {
    let mut named = 2166136261;
    let mut nodes = vec![(0, tree.root_at(start).unwrap())];
    let mut errors = Vec::new();
    while let Some((d, n)) = nodes.pop() {
        let r = n.range();
        for w in [
            d,
            usize::from(n.term()),
            r.start,
            r.end,
            usize::from(n.is_packed()),
        ] {
            hash(&mut named, w as u32);
        }
        if n.is_error() {
            errors.push([r.start, r.end]);
        }
        nodes.extend(n.children().rev().map(|c| (d + 1, c)));
    }
    let objects: Vec<_> = tree.raw().wast_objects().collect();
    let physical: Vec<_> = objects
        .iter()
        .map(|o| {
            let words = o.term().is_none().then(|| {
                let words = o.words().iter().flatten().copied().collect::<Vec<_>>();
                *buffers
                    .get(&words)
                    .expect("packed words absent from pinned buffers")
            });
            json!([
                o.depth(),
                o.term().map_or(-1, i32::from),
                o.range().start,
                o.range().end,
                o.lookahead(),
                words
            ])
        })
        .collect();
    let shares = previous.map_or_else(Vec::new, |s| {
        mount(s, |_, old| {
            objects
                .iter()
                .enumerate()
                .filter_map(|(i, o)| {
                    old.raw()
                        .wast_objects()
                        .position(|b| o.same_object(&b))
                        .map(|j| [i, j])
                })
                .collect()
        })
    });
    json!({"start":start,"physical":physical,"named":named,"errors":errors,"shares":shares})
}

fn rows() -> impl Iterator<Item = &'static str> {
    include_str!("fixtures/wast_xml_mounts.jsonl")
        .lines()
        .chain(include_str!("fixtures/rust_wrapper_edits.jsonl").lines())
}

fn replay_case(lang: &str, host: &str, growing: bool) {
    let row = rows()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|r| r["lang"] == lang && r["host"] == host && r["growing"] == growing)
        .unwrap();
    let buffers = serde_json::from_value::<Vec<Vec<u16>>>(row["buffers"].clone())
        .unwrap()
        .into_iter()
        .enumerate()
        .map(|(i, w)| (w, i))
        .collect();
    // Exercise full parseMixed separately from the state worker's stopAt.
    // The deferred adapter can supply an already loaded parser synchronously.
    let ext = if host == "markdown" {
        let p = if lang == "rust" {
            P::Rust(rust_language().clone())
        } else if lang == "xml" {
            P::Xml(xml_language().clone())
        } else {
            P::Wast(wast_language().clone())
        };
        codemirror_languages::language::markdown::markdown_utf16_with_deferred_code_languages(
            Default::default(),
            Arc::new(|_| None),
            Some(p),
        )
    } else {
        attach(lang, host, false)
    };
    let mut current = state(row["doc"].as_str().unwrap(), ext.clone());
    let mut prev = None;
    for (i, step) in row["steps"].as_array().unwrap().iter().enumerate() {
        if !step["change"].is_null() {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(step["change"].clone()).unwrap();
            let change = ChangeSet::of(
                current.text().len(),
                [Change::new(
                    from..to,
                    current
                        .to_text(&insert.encode_utf16().collect::<Vec<_>>())
                        .unwrap(),
                )],
            )
            .unwrap();
            let next = current.update(&change, None).unwrap().state;
            prev = Some(std::mem::replace(&mut current, next));
        }
        let cold = state(
            &String::from_utf16(&current.text().to_units()).unwrap(),
            ext.clone(),
        );
        for (s, mode) in [(&cold, "cold"), (&current, "warm")] {
            let mut result = mount(s, |start, t| observe(start, t, prev.as_ref(), &buffers));
            let regions = if lang == "rust" {
                rust_language().find_regions_utf16(s)
            } else if lang == "xml" {
                xml_language().find_regions_utf16(s)
            } else {
                wast_language().find_regions_utf16(s)
            };
            result["regions"] = json!(
                regions
                    .unwrap()
                    .into_iter()
                    .map(|r| [r.start, r.end])
                    .collect::<Vec<_>>()
            );
            assert_eq!(result, step[mode], "{lang} {host} step {i} {mode}");
            let pos = result["start"].as_u64().unwrap() as usize + 1;
            let active = if lang == "rust" {
                rust_language().is_active_at_utf16(s, pos, Assoc::Before)
            } else if lang == "wast" {
                wast_language().is_active_at_utf16(s, pos, Assoc::Before)
            } else {
                xml_language().is_active_at_utf16(s, pos, Assoc::Before)
            };
            assert!(active.unwrap());
        }
    }
}
#[test]
fn resolved_fences_publish_the_warm_tree_only_after_idle() {
    use codemirror_languages::language::markdown::{
        markdown_code_worker_utf16, markdown_utf16_with_code_language_resolver,
    };
    use codemirror_view::view::utf16::EditorView;
    for r in rows()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .filter(|r| r["host"] == "markdown" && r["growing"] == false)
    {
        let parser = if r["lang"] == "rust" {
            P::Rust(rust_language().clone())
        } else if r["lang"] == "xml" {
            P::Xml(xml_language().clone())
        } else {
            P::Wast(wast_language().clone())
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let called = calls.clone();
        let ext = markdown_utf16_with_code_language_resolver(
            Default::default(),
            Arc::new(move |_| {
                called.fetch_add(1, Ordering::Relaxed);
                Some(parser.clone())
            }),
            None,
        );
        let mut view = EditorView::new(state(r["doc"].as_str().unwrap(), ext));
        let worker = markdown_code_worker_utf16();
        let before = view.state().clone();
        let buffers = serde_json::from_value::<Vec<Vec<u16>>>(r["buffers"].clone())
            .unwrap()
            .into_iter()
            .enumerate()
            .map(|(i, w)| (w, i))
            .collect();
        let check = |s: &EditorState, old, expected: &Value| {
            let mut got = mount(s, |start, t| observe(start, t, old, &buffers));
            let md = markdown_syntax_utf16(s).unwrap().unwrap();
            got["regions"] = json!(
                md.code_overlays()[0]
                    .included_ranges()
                    .iter()
                    .map(|r| [r.start, r.end])
                    .collect::<Vec<_>>()
            );
            let mut tree = expected.clone();
            tree.as_object_mut().unwrap().remove("selections");
            assert_eq!(got, tree, "{} staged", r["lang"]);
        };
        let rules = state(
            r["doc"].as_str().unwrap(),
            attach(r["lang"].as_str().unwrap(), "markdown", false),
        );
        check(&rules, None, &r["stages"][0]);
        check(&before, None, &r["stages"][0]);
        assert_eq!(
            json!(calls.swap(0, Ordering::Relaxed)),
            r["stages"][0]["selections"]
        );
        let ticket = worker.pending(&view).unwrap().unwrap();
        assert!(
            !worker
                .run(&mut view, &ticket, 1, ())
                .unwrap()
                .unwrap()
                .published
        );
        check(view.state(), None, &r["stages"][0]);
        // Discarded private work is not part of the edit's resolver count.
        calls.store(0, Ordering::Relaxed);
        let stale = worker.pending(&view).unwrap().unwrap();
        use codemirror_state::utf16::{ChangeSpec, TransactionChanges, TransactionSpec};
        let replacement = "heading".encode_utf16().collect::<Vec<_>>();
        view.dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range: 0..5,
                insert: TextInput::Units(&replacement),
            }])),
            ..Default::default()
        }])
        .unwrap();
        assert!(
            worker
                .run(&mut view, &stale, usize::MAX, ())
                .unwrap()
                .is_none()
        );
        check(view.state(), Some(&before), &r["stages"][1]);
        assert_eq!(
            json!(calls.swap(0, Ordering::Relaxed)),
            r["stages"][1]["selections"]
        );
        let changed = view.state().clone();
        let ticket = worker.pending(&view).unwrap().unwrap();
        assert!(
            worker
                .run(&mut view, &ticket, usize::MAX, ())
                .unwrap()
                .unwrap()
                .published
        );
        assert_eq!(
            json!(calls.load(Ordering::Relaxed)),
            r["stages"][2]["selections"]
        );
        check(view.state(), Some(&changed), &r["stages"][2]);
        check(&before, None, &r["stages"][0]);
    }
}

fn replay(lang: &str, host: &str) {
    for growing in [false, true] {
        replay_case(lang, host, growing);
    }
}
#[test]
fn wast_fence() {
    replay("wast", "markdown");
}
#[test]
fn rust_body_and_fence() {
    replay("rust", "frontmatter");
    replay("rust", "markdown");
}
#[test]
fn wast_body() {
    replay("wast", "frontmatter");
}
#[test]
fn xml_fence() {
    replay("xml", "markdown");
}
#[test]
fn xml_body() {
    replay("xml", "frontmatter");
}

#[test]
fn strict_failure_does_not_publish_a_recovered_mount() {
    for lang in ["xml", "wast", "rust"] {
        for host in ["markdown", "frontmatter"] {
            let (form, invalid) = if lang == "rust" {
                ("fn f() {} ", "fn (")
            } else if lang == "xml" {
                ("<node/>", "<a x=>")
            } else {
                ("(func) ", ")")
            };
            let head = if host == "markdown" {
                "```\n"
            } else {
                "---\nk: test\n---\n"
            };
            let end = if host == "markdown" { "\n```" } else { "" };
            let doc = format!("{head}{}{end}", form.repeat(800));
            let old = state(&doc, attach(lang, host, true));
            let pos = head.len() + form.len() * if lang == "rust" { 200 } else { 400 };
            let change = ChangeSet::of(
                old.text().len(),
                [Change::new(
                    pos..pos,
                    old.to_text(&invalid.encode_utf16().collect::<Vec<_>>())
                        .unwrap(),
                )],
            )
            .unwrap();
            let next = old.update(&change, None);
            let pin = rows()
                .map(|l| serde_json::from_str::<Value>(l).unwrap())
                .find(|r| r["lang"] == lang && r["host"] == host)
                .unwrap();
            assert!(
                matches!(next, Err(codemirror_state::EditError::Configuration(
            codemirror_state::ConfigurationError::StrictSyntax(codemirror_syntax::ParseError::UnexpectedToken {offset,..})
        )) if offset as u64 == pin["error"].as_u64().unwrap()),
                "{lang} {host} expected {}",
                pin["error"]
            );
            mount(&old, |_, tree| assert!(!tree.root().is_error()));
        }
    }
}
