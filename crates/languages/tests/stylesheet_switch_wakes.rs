use codemirror_languages::{
    language::{
        css::{CssUnitClockScheduler, CssUnitIdleClock, css_language},
        java::{JavaUnitClockScheduler, JavaUnitIdleClock},
        json::{JsonUnitClockScheduler, JsonUnitIdleClock},
        rust::{RustUnitClockScheduler, RustUnitIdleClock},
    },
    language_data::{java_language, json_language, rust_language},
};
use codemirror_state::utf16::{
    Compartment, EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::Value;

enum Kind {
    Css,
    Json,
    Rust,
    Java,
}
impl Kind {
    fn extension(&self) -> Extension {
        match self {
            Self::Css => css_language().timed_viewport_extension_utf16(|| 1000),
            Self::Json => json_language().timed_viewport_extension_utf16(|| 1000),
            Self::Java => java_language().timed_viewport_extension_utf16(|| 1000),
            Self::Rust => rust_language().timed_viewport_extension_utf16(|| 1000),
        }
    }
}
macro_rules! worker {
    ($kind:expr, |$w:ident $(,$clock:ident)?| $body:expr) => {{
        macro_rules! use_worker {
            ($scheduler:ident, $signals:ident) => {{
                $(use $signals as $clock;)?
                let $w = $scheduler::view_worker();
                $body
            }};
        }
        match $kind {
            Kind::Css => use_worker!(CssUnitClockScheduler, CssUnitIdleClock),
            Kind::Json => use_worker!(JsonUnitClockScheduler, JsonUnitIdleClock),
            Kind::Rust => use_worker!(RustUnitClockScheduler, RustUnitIdleClock),
            Kind::Java => use_worker!(JavaUnitClockScheduler, JavaUnitIdleClock),
        }
    }};
}
fn drain(view: &mut EditorView, kind: &Kind) {
    worker!(kind, |w, Clock| {
        for _ in 0..8 {
            let Some(t) = w.pending(view).unwrap() else {
                return;
            };
            w.run(
                view,
                &t,
                usize::MAX,
                Clock {
                    now_ms: &mut || 1000,
                    time_remaining_ms: None,
                    input_pending: None,
                },
            )
            .unwrap();
        }
        panic!("worker did not drain")
    });
}
#[test]
fn pending_or_idle_wakes_survive_covered_and_uncovered_switches_in_both_directions() {
    for line in include_str!("fixtures/stylesheet_switch_wakes.jsonl").lines() {
        let r: Value = serde_json::from_str(line).unwrap();
        let (a, b) = match r["source"].as_str().unwrap() {
            "css" => (Kind::Css, Kind::Json),
            "json" => (Kind::Json, Kind::Css),
            "rust" => (Kind::Rust, Kind::Java),
            _ => unreachable!(),
        };
        let doc = if matches!(a, Kind::Rust) {
            "// shared comment\n".repeat(350)
        } else {
            format!("[\n{}0]", format!("\"{}\",\n", "a".repeat(160)).repeat(38))
        };
        let units: Vec<_> = doc.encode_utf16().collect();
        let end = r["end"].as_u64().unwrap() as usize;
        let slot = Compartment::new();
        let ext = a.extension();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            slot.of(ext.clone()),
        )
        .unwrap();
        let mut view = EditorView::new(state.clone());
        let mut independent = EditorView::new(state);
        view.set_viewport(Viewport::new(view.state().text(), 0..end, []).unwrap())
            .unwrap();
        let stale = worker!(&a, |w| w.pending(&view).unwrap().unwrap());
        if r["pending"] == false {
            drain(&mut view, &a);
        }
        let replace = |v: &mut EditorView, e| {
            v.dispatch(&[TransactionSpec {
                effects: &[slot.reconfigure(e)],
                ..Default::default()
            }])
            .unwrap();
        };
        replace(&mut view, b.extension());
        let check =
            |kind: &Kind, view: &EditorView| worker!(kind, |w| w.pending(view).unwrap().is_some());
        assert_eq!(check(&b, &view), r["queued"], "{r}");
        assert!(!check(&a, &view));
        let reject = |kind: &Kind, v: &mut EditorView| {
            worker!(kind, |w, Clock| assert!(
                w.run(
                    v,
                    &stale,
                    usize::MAX,
                    Clock {
                        now_ms: &mut || panic!("stale host callback sampled clock"),
                        time_remaining_ms: None,
                        input_pending: None
                    }
                )
                .unwrap()
                .is_none()
            ));
        };
        reject(&a, &mut view);
        reject(&b, &mut view);
        reject(&a, &mut independent);
        drain(&mut view, &b);
        replace(&mut view, ext);
        assert_eq!(check(&a, &view), r["back"], "{r}");
        reject(&a, &mut view);
        replace(&mut view, Extension::default());
        assert!(!check(&a, &view));
        replace(&mut view, b.extension());
        assert_eq!(check(&b, &view), r["fresh"], "{r}");
        assert!(check(&a, &independent));
    }
}
