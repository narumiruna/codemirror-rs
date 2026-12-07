use codemirror_languages::{
    language::{
        lezer::{LrStateExt, ParseError, SyntaxTree},
        rust::*,
        wast::*,
        xml::*,
    },
    language_data::{
        NativeLanguage, rust_language,
        viewport::{LrViewportExt, WastViewportExt},
        wast_language, xml_language,
    },
};
use codemirror_state::{Text, utf16::*};
use codemirror_view::view::{
    self,
    utf16::{EditorView, Viewport},
};
use serde_json::{Value, json};
use std::{num::NonZeroUsize, sync::Arc};

fn pin(lang: &str) -> Value {
    include_str!("fixtures/wast_xml_scroll.jsonl")
        .lines()
        .chain(include_str!("fixtures/rust_scroll.jsonl").lines())
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|r| r["lang"] == lang)
        .unwrap()
}
fn num(v: &Value) -> usize {
    serde_json::from_value(v.clone()).unwrap()
}
fn source(p: &Value) -> String {
    (p["line"].as_str().unwrap().to_owned() + "\r\n").repeat(num(&p["repeats"]))
}
fn check(tree: &SyntaxTree, stage: &Value, bytes: bool) {
    let mut hash = 2166136261u32;
    let mut count = 0;
    let mut stack = vec![(0, tree.root())];
    while let Some((d, n)) = stack.pop() {
        let r = n.range();
        for w in [
            d,
            usize::from(n.term()),
            r.start,
            r.end,
            usize::from(n.is_packed()),
        ] {
            hash = (hash ^ w as u32).wrapping_mul(16777619);
        }
        count += 1;
        stack.extend(n.children().rev().map(|c| (d + 1, c)));
    }
    let key = if bytes { "byteHash" } else { "hash" };
    assert_eq!(json!([count, hash]), json!([stage["count"], stage[key]]));
}
fn physical(
    tree: &codemirror_syntax::SyntaxTree,
    previous: Option<&codemirror_syntax::SyntaxTree>,
    stage: &Value,
) {
    let mut hash = 2166136261u32;
    let mut count = 0;
    let mut pairs = Vec::new();
    for (i, obj) in tree.wast_objects().enumerate() {
        if let Some(j) =
            previous.and_then(|old| old.wast_objects().position(|other| obj.same_object(&other)))
        {
            pairs.push([i, j]);
        }
        let range = obj.range();
        for w in [
            obj.depth(),
            usize::from(obj.term().unwrap_or(u16::MAX)),
            range.start,
            range.end,
            obj.lookahead(),
        ]
        .into_iter()
        .chain(obj.words().iter().flatten().copied().map(usize::from))
        {
            hash = (hash ^ w as u32).wrapping_mul(16777619);
        }
        count += 1;
    }
    assert_eq!(
        json!([count, hash, pairs]),
        json!([stage["objects"], stage["layout"], stage["shared"]])
    );
}
macro_rules! jobs {
    ($lang:expr, $pin:expr) => {{
        let p = $pin;
        let strict = $lang.configure(Some(true), Some("same name"));
        let inherit = strict.configure(None, None);
        let recover = inherit.configure(Some(false), None);
        assert!(strict != inherit && inherit != recover);
        let broken = source(&p) + p["invalid"].as_str().unwrap();
        let units = broken.replace("\r\n", "\n").encode_utf16().collect::<Vec<_>>();
        let mut byte_job = inherit.parse_job(Text::new(&broken));
        let mut unit_job = inherit.parse_job_utf16(units.clone());
        let visible = &p["results"]["scrolledEdit"];
        assert!(!byte_job.advance(num(&visible["bytes"]), usize::MAX).unwrap().output.unwrap().complete);
        assert!(!unit_job.advance(num(&visible["coverage"]), usize::MAX).unwrap().output.unwrap().complete);
        for (err, key) in [
            (byte_job.advance(broken.len(), usize::MAX).unwrap_err(), "byteError"),
            (inherit.parse(&broken).unwrap_err(), "byteError"),
            (unit_job.advance(units.len(), usize::MAX).unwrap_err(), "error"),
            (inherit.parse_utf16(&units).unwrap_err(), "error"),
        ] {
            assert!(matches!(err, ParseError::UnexpectedToken { offset, .. } if offset == num(&p[key])));
        }
        for (label, config) in [("good", strict), ("bad", recover)] {
            let mut doc = source(&p);
            if label == "bad" {
                doc.push_str(p["invalid"].as_str().unwrap());
            }
            let units = doc.replace("\r\n", "\n").encode_utf16().collect::<Vec<_>>();
            let mut b = config.parse_job(Text::new(&doc));
            let mut u = config.parse_job_utf16(units.clone());
            for (target, byte, suffix) in [
                (
                    num(&p["visible"]),
                    num(&p["results"]["scrolledEdit"]["bytes"]),
                    "Private",
                ),
                (units.len(), doc.len(), "Cold"),
            ] {
                let expected = &p["results"][format!("{label}{suffix}")];
                let out = u.advance(target, usize::MAX).unwrap().output.unwrap();
                assert_eq!(out.parsed_to, target);
                check(&out.tree, expected, false);
                let out = b.advance(byte, usize::MAX).unwrap().output.unwrap();
                assert_eq!(out.parsed_to, byte);
                check(&out.tree, expected, true);
            }
        }
    }};
}
#[test]
fn wast_jobs() {
    jobs!(wast_language(), pin("wast"));
}
#[test]
fn xml_jobs() {
    jobs!(xml_language(), pin("xml"));
}

macro_rules! units {
    ($lang:expr, $pin:expr, $syntax:ident, $worker:ident, $clock:ident, $err:ident) => {{
        let p = $pin;
        let results = &p["results"];
        let raw = source(&p).encode_utf16().collect::<Vec<_>>();
        let invalid = p["invalid"].as_str().unwrap().encode_utf16().collect::<Vec<_>>();
        let strict = $lang.configure(Some(true), Some("same name"));
        let inherit = strict.configure(None, None);
        let recover = inherit.configure(Some(false), None);
        let quota = NonZeroUsize::new(20_000).unwrap();
        let slot = Compartment::new();
        let start = EditorState::new_with_extensions(
            TextInput::Units(&raw), EditorSelection::single(0, 0),
            slot.of(inherit.stock_viewport_extension_utf16(quota)),
        ).unwrap();
        let syntax = |s: &EditorState| $syntax(s).unwrap().unwrap();
        let mut previous = None::<EditorState>;
        let mut observe = |s: &EditorState, key: &str, lang| {
            let old = previous.replace(s.clone()).as_ref().map(syntax);
            let out = syntax(s);
            assert!(out.language() == lang, "{key}");
            assert_eq!(out.parsed_to(), num(&results[key]["coverage"]), "{key}");
            check(out.tree(), &results[key], false);
            physical(out.tree().raw(), old.as_ref().map(|s| s.tree().raw()), &results[key]);
        };
        observe(&start, "initial", &inherit);
        let mut view = EditorView::new(start.clone());
        let worker = $worker::view_worker();
        let wake = |view: &mut EditorView| {
            let ticket = worker.pending(view).unwrap().unwrap();
            let clock = $clock { now_ms: &mut || 1000, time_remaining_ms: None, input_pending: None };
            worker.run(view, &ticket, usize::MAX, clock)
        };
        let end = view.state().text().len();
        let visible = num(&p["visible"]);
        view.set_viewport(Viewport::new(view.state().text(), visible - 30..visible, []).unwrap()).unwrap();
        assert!(Arc::ptr_eq(&syntax(&start), &syntax(view.state())));
        view.dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range: end..end, insert: TextInput::Units(&invalid),
            }])),
            ..Default::default()
        }]).unwrap();
        let bad = view.state().clone();
        observe(&bad, "scrolledEdit", &inherit);
        assert!(matches!(wake(&mut view), Err($err::Parse(ParseError::UnexpectedToken { offset, .. }))
            if offset == num(&p["error"])));
        assert!(Arc::ptr_eq(&syntax(&bad), &syntax(view.state())));
        view.dispatch(&[TransactionSpec {
            effects: &[slot.reconfigure(recover.stock_viewport_extension_utf16(quota))],
            ..Default::default()
        }]).unwrap();
        observe(view.state(), "recover", &recover);
        for (visible, eof, lang) in [
            ("recoverVisible", "recoveredEOF", &recover),
            ("restoreVisible", "restoredEOF", &strict),
        ] {
            if eof == "restoredEOF" {
                view.dispatch(&[TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                        range: end..end + invalid.len(), insert: TextInput::Units(&[]),
                    }])),
                    effects: &[slot.reconfigure(strict.stock_viewport_extension_utf16(quota))],
                    ..Default::default()
                }]).unwrap();
                observe(view.state(), "restore", &strict);
            }
            for key in [visible, eof] {
                assert!(wake(&mut view).unwrap().unwrap().published);
                observe(view.state(), key, lang);
            }
            assert!(worker.pending(&view).unwrap().is_none());
        }
        check(syntax(&bad).tree(), &results["scrolledEdit"], false);
    }};
}
#[test]
fn wast_unit_worker() {
    units!(
        wast_language(),
        pin("wast"),
        wast_syntax_utf16,
        WastUnitClockScheduler,
        WastUnitIdleClock,
        WastUnitViewportError
    );
}
#[test]
fn xml_unit_worker() {
    units!(
        xml_language(),
        pin("xml"),
        xml_syntax_utf16,
        XmlUnitClockScheduler,
        XmlUnitIdleClock,
        XmlUnitViewportError
    );
}

macro_rules! bytes {
    ($lang:expr, $pin:expr, $extension:expr, $syntax:ident, $idle:ident, $run:ident $(, $id:expr)?) => {{
        use codemirror_state::{Change, ChangeSet, Compartment, EditorState, Transaction};
        let p = $pin;
        let results = &p["results"];
        let raw = source(&p);
        let end = raw.len();
        let invalid = p["invalid"].as_str().unwrap();
        let strict = $lang.configure(Some(true), Some("same name"));
        let inherit = strict.configure(None, None);
        let recover = inherit.configure(Some(false), None);
        let ext = $extension;
        let slot = Compartment::new();
        let mut view = view::EditorView::new(
            EditorState::with_extensions(&raw, slot.of(ext(&inherit))).unwrap()
        );
        let mut previous = None::<EditorState>;
        let mut observe = |view: &view::EditorView<()>, key: &str| {
            let old = previous.replace(view.state().clone()).and_then(|s| s.$syntax($($id,)? 0));
            let out = view.$syntax($($id,)? 0).unwrap();
            assert_eq!(out.parsed_to, num(&results[key]["bytes"]), "{key}");
            check(&out.tree, &results[key], true);
            physical(out.fragment_tree_utf16.as_ref().unwrap(),
                old.as_ref().and_then(|s| s.fragment_tree_utf16.as_deref()), &results[key]);
        };
        let wake = |view: &mut view::EditorView<()>| view.$run($($id,)? &view.$idle($($id)?).unwrap(), usize::MAX);
        let edit = |range, insert: &str| Transaction::new(ChangeSet::single(Change::new(range, insert)).unwrap());
        observe(&view, "initial");
        let v = num(&results["scrolledEdit"]["bytes"]);
        let start = num(&p["byteViewportFrom"]);
        view.set_viewport_geometry(view::Viewport::new(view.state().text(), start..v, []).unwrap()).unwrap();
        view.update(edit(end..end, invalid), (), |_| (None, ())).unwrap();
        observe(&view, "scrolledEdit");
        let saved = view.$syntax($($id,)? 0).unwrap();
        assert!(matches!(wake(&mut view), Err(view::ParseViewportError::Parse(ParseError::UnexpectedToken { offset, .. }))
            if offset == num(&p["byteError"])));
        assert!(Arc::ptr_eq(&saved, &view.$syntax($($id,)? 0).unwrap()));
        view.update(Transaction::default().with_effects([slot.reconfigure(ext(&recover))]), (), |_| (None, ())).unwrap();
        observe(&view, "recover");
        for (visible, eof) in [("recoverVisible", "recoveredEOF"), ("restoreVisible", "restoredEOF")] {
            if eof == "restoredEOF" {
                let repair = edit(end..end + invalid.len(), "").with_effects([slot.reconfigure(ext(&strict))]);
                view.update(repair, (), |_| (None, ())).unwrap();
                observe(&view, "restore");
            }
            for key in [visible, eof] {
                assert!(wake(&mut view).unwrap().unwrap().published);
                observe(&view, key);
            }
            assert!(view.$idle($($id)?).is_none());
        }
    }};
}
#[test]
fn wast_byte_worker() {
    bytes!(
        wast_language(),
        pin("wast"),
        |p: &codemirror_languages::language_data::WastLanguage| p.viewport_extension().unwrap(),
        wast_syntax_tree,
        wast_idle_work,
        run_wast_idle
    );
}
#[test]
fn rust_jobs() {
    jobs!(rust_language(), pin("rust"));
}

#[test]
fn rust_unit_worker() {
    units!(
        rust_language(),
        pin("rust"),
        rust_syntax_utf16,
        RustUnitClockScheduler,
        RustUnitIdleClock,
        RustUnitViewportError
    );
}

#[test]
fn rust_byte_worker() {
    bytes!(
        rust_language(),
        pin("rust"),
        codemirror_languages::language_data::RustLanguage::viewport_extension,
        lr_syntax_tree,
        lr_idle_work,
        run_lr_idle,
        NativeLanguage::Rust
    );
}

#[test]
fn xml_byte_worker() {
    bytes!(
        xml_language(),
        pin("xml"),
        codemirror_languages::language_data::XmlLanguage::viewport_extension,
        xml_syntax_tree,
        xml_idle_work,
        run_xml_idle
    );
}
