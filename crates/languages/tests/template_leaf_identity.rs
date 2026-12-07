use codemirror_languages::language::{
    TemplateMixedParser,
    angular::{angular_extension, angular_syntax_utf16},
    html::HtmlUnitMount,
    jinja::{jinja_syntax_utf16, jinja_utf16_extension},
    liquid::{liquid_syntax_utf16, liquid_utf16_extension},
    php::{php_syntax_utf16, php_utf16_extension},
    template_view_worker_utf16,
    vue::{vue_extension, vue_syntax_utf16},
};
use codemirror_state::utf16::{
    ChangeSpec, EditorSelection, EditorState, TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::EditorView;
use serde_json::Value;

fn force(view: &mut EditorView) {
    let worker = template_view_worker_utf16();
    for _ in 0..32 {
        let Some(ticket) = worker.pending(view).unwrap() else {
            break;
        };
        worker.run(view, &ticket, 1000, ()).unwrap();
    }
    assert_eq!(
        TemplateMixedParser::published_to_utf16(view.state()).unwrap(),
        Some(view.state().text().len())
    );
}

fn check_script_pair(old: &[HtmlUnitMount], new: &[HtmlUnitMount], kind: &str) {
    fn scripts(mounts: &[HtmlUnitMount]) -> Vec<&HtmlUnitMount> {
        mounts
            .iter()
            .filter(|m| m.tree().root().name() == "Script")
            .collect()
    }
    let old = scripts(old);
    let new = scripts(new);
    assert_eq!((old.len(), new.len()), (2, 2), "{kind}");
    assert!(!std::ptr::eq(old[0].tree(), new[0].tree()), "{kind}");
    assert!(std::ptr::eq(old[1].tree(), new[1].tree()), "{kind}");
}

// Match the two nested scripts in the browser host probe. The outer-language
// token before <main> splits the HTML overlay for Jinja, Liquid and PHP.
#[test]
fn nested_script_reuse_stays_within_an_included_html_segment() {
    for (kind, header, ext) in [
        ("angular", "[prop]=\"p\"", angular_extension()),
        ("vue", "v-bind:p=\"p\"", vue_extension()),
        ("jinja", "{{ x }}", jinja_utf16_extension()),
        ("liquid", "{{ x }}", liquid_utf16_extension()),
        ("php", "<?= $x ?>", php_utf16_extension()),
    ] {
        let prefix = match kind {
            "angular" | "vue" => format!("<p {header}></p>"),
            _ => header.to_owned(),
        };
        let doc = format!(
            "<!--{}-->\n{prefix}<main><script>{}let tail=2;</script><b>{}</b><script>let stable=7;</script><i>right</i></main>",
            ".".repeat(3110),
            "function f(){return 1234;}\n".repeat(200),
            "g".repeat(160)
        );
        let mut view = EditorView::new(
            EditorState::new_with_extensions(
                TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
                EditorSelection::single(0, 0),
                ext,
            )
            .unwrap(),
        );
        force(&mut view);
        let before = view.state().clone();
        let mut edits = Vec::new();
        if matches!(kind, "angular" | "vue") {
            let at = doc.find(header).unwrap() + if kind == "angular" { 5 } else { 6 };
            edits.push(ChangeSpec {
                range: at..at + 1,
                insert: TextInput::Units(if kind == "angular" {
                    &[b' ' as u16]
                } else {
                    &[b':' as u16]
                }),
            });
        }
        let at = doc.find("tail=2").unwrap() + 5;
        edits.push(ChangeSpec {
            range: at..at + 1,
            insert: TextInput::Units(&[b'3' as u16]),
        });
        view.dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&edits)),
            ..Default::default()
        }])
        .unwrap();
        force(&mut view);
        macro_rules! check {
            ($read:ident, $base:ident $(.$unwrap:ident())?) => {{
                let old = $read(&before).unwrap().unwrap();
                let new = $read(view.state()).unwrap().unwrap();
                check_script_pair(old.$base()$(.$unwrap())?.mounts(), new.$base()$(.$unwrap())?.mounts(), kind);
            }};
        }
        match kind {
            "angular" => check!(angular_syntax_utf16, host),
            "vue" => check!(vue_syntax_utf16, host),
            "jinja" => check!(jinja_syntax_utf16, base_overlay.unwrap()),
            "liquid" => check!(liquid_syntax_utf16, base_overlay.unwrap()),
            "php" => check!(php_syntax_utf16, base_overlay.unwrap()),
            _ => unreachable!(),
        }
    }
}

#[test]
fn unchanged_mounted_scripts_have_the_pinned_physical_identity() {
    for line in include_str!("fixtures/template_leaf_identity.jsonl").lines() {
        let r: Value = serde_json::from_str(line).unwrap();
        let kind = r["kind"].as_str().unwrap();
        let name = r["name"].as_str().unwrap();
        let at = r["at"].as_u64().unwrap() as usize;
        let del = r["del"].as_u64().unwrap() as usize;
        let script = "<script>let p=1;</script>";
        let pad = format!(
            "<!--{}-->",
            ".".repeat(r["dots"].as_u64().unwrap() as usize)
        );
        let text = if name == "large-shift" {
            format!("<p>start</p>{pad}<b>guard</b>{script}")
        } else {
            format!(
                "{}{script}<b>guard</b>{pad}<p>end</p>",
                if name == "large-middle" {
                    format!("<p>start</p><i>{}</i>", ".".repeat(60))
                } else {
                    String::new()
                }
            )
        };
        let ext = match kind {
            "angular" => angular_extension(),
            "vue" => vue_extension(),
            "jinja" => jinja_utf16_extension(),
            "liquid" => liquid_utf16_extension(),
            _ => php_utf16_extension(),
        };
        let mut view = EditorView::new(
            EditorState::new_with_extensions(
                TextInput::Units(&text.encode_utf16().collect::<Vec<_>>()),
                EditorSelection::single(0, 0),
                ext,
            )
            .unwrap(),
        );
        force(&mut view);
        let old = view.state().clone();
        view.dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range: at..at + del,
                insert: TextInput::Units(
                    &r["insert"]
                        .as_str()
                        .unwrap()
                        .encode_utf16()
                        .collect::<Vec<_>>(),
                ),
            }])),
            ..Default::default()
        }])
        .unwrap();
        force(&mut view);
        macro_rules! check {($read:ident,$base:ident $(.$unwrap:ident())?)=>{{
            let before=$read(&old).unwrap().unwrap(); let after=$read(view.state()).unwrap().unwrap();
            let old=&before.$base()$(.$unwrap())?.mounts()[0]; let new=&after.$base()$(.$unwrap())?.mounts()[0];
            assert_eq!(new.range().start,old.range().start+usize::from(name=="large-shift"));
            assert_eq!(new.tree().root().name(),"Script");
            assert_eq!(std::ptr::eq(old.tree(),new.tree()),r["same"].as_bool().unwrap(),"{kind}: {name}");
        }}}
        match kind {
            "angular" => check!(angular_syntax_utf16, host),
            "vue" => check!(vue_syntax_utf16, host),
            "jinja" => check!(jinja_syntax_utf16, base_overlay.unwrap()),
            "liquid" => check!(liquid_syntax_utf16, base_overlay.unwrap()),
            "php" => check!(php_syntax_utf16, base_overlay.unwrap()),
            _ => unreachable!(),
        }
    }
}
