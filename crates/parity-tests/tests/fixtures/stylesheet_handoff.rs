// Shared by the headless replay and the GPUI timer host.
use codemirror_rs::{
    language::{
        css::{CssUnitClockScheduler, CssUnitIdleClock, css_syntax_utf16, utf16::css_extension},
        json::{
            JsonUnitClockScheduler, JsonUnitIdleClock, json_extension_utf16, json_syntax_utf16,
        },
        less::{LessUnitClockScheduler, less_syntax_utf16, utf16::less_extension},
        sass::{SassDialect, SassUnitClockScheduler, sass_syntax_utf16, utf16::sass_extension},
    },
    utf16::{
        Compartment, EditorSelection, EditorState, TextInput, TransactionSpec,
        view::{EditorView, Viewport},
    },
};
use serde_json::Value;
use std::sync::Arc;

pub struct Handoff {
    pub view: EditorView,
    slot: Compartment,
    pin: Value,
}

impl Handoff {
    pub fn new(pin: Value) -> Self {
        let slot = Compartment::new();
        let units: Vec<_> = "/* comment */\n".repeat(700).encode_utf16().collect();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            slot.of(css_extension()),
        )
        .unwrap();
        let mut view = EditorView::new(state);
        view.set_viewport(
            Viewport::new(view.state().text(), 0..4100, std::iter::once(0..4100)).unwrap(),
        )
        .unwrap();
        Self { view, slot, pin }
    }

    pub fn spend(&mut self) {
        let w = CssUnitClockScheduler::view_worker();
        let t = w.pending(&self.view).unwrap().unwrap();
        let mut ticks = 0;
        let step = w
            .run(
                &mut self.view,
                &t,
                usize::MAX,
                CssUnitIdleClock {
                    now_ms: &mut || {
                        ticks += 1;
                        if ticks > 2 { 4101 } else { 1000 }
                    },
                    time_remaining_ms: Some(&mut || 100),
                    input_pending: None,
                },
            )
            .unwrap()
            .unwrap();
        assert!(step.rounds > 0);
    }

    pub fn switch(&mut self) {
        let ext = match self.pin["dialect"].as_str().unwrap() {
            "css" => css_extension(),
            "less" => less_extension(),
            "json" => json_extension_utf16(),
            "scss" => sass_extension(SassDialect::Scss),
            "sass" => sass_extension(SassDialect::Indented),
            _ => unreachable!(),
        };
        self.view
            .dispatch(&[TransactionSpec {
                effects: &[self.slot.reconfigure(ext)],
                ..Default::default()
            }])
            .unwrap();
        self.attempt(4101, !self.pin["unchanged"].as_bool().unwrap());
    }

    #[cfg(test)]
    pub fn detach_and_install_json(&mut self) {
        for ext in [
            codemirror_rs::utf16::Extension::default(),
            json_extension_utf16(),
        ] {
            self.view
                .dispatch(&[TransactionSpec {
                    effects: &[self.slot.reconfigure(ext)],
                    ..Default::default()
                }])
                .unwrap();
        }
        self.attempt(4101, true);
    }

    pub fn credit(&mut self, position: usize) {
        self.view.set_focus(true).unwrap();
        self.view
            .dispatch(&[TransactionSpec {
                selection: Some(&EditorSelection::single(position, position)),
                ..Default::default()
            }])
            .unwrap();
        self.attempt(
            31000,
            self.pin["credit"][position - 1][1].as_bool().unwrap(),
        );
    }

    fn attempt(&mut self, now: u64, publish: bool) {
        macro_rules! run {
            ($worker:ident, $clock:ident, $syntax:ident) => {{
                let w = $worker::view_worker();
                let before = $syntax(self.view.state()).unwrap().unwrap();
                let ticket = w
                    .pending(&self.view)
                    .unwrap()
                    .expect("viewport or input requested work");
                let step = w
                    .run(
                        &mut self.view,
                        &ticket,
                        usize::MAX,
                        $clock {
                            now_ms: &mut || now,
                            time_remaining_ms: Some(&mut || 100),
                            input_pending: None,
                        },
                    )
                    .unwrap();
                assert_eq!(
                    step.is_some_and(|s| s.published),
                    publish,
                    "{} at {now}",
                    self.pin
                );
                let after = $syntax(self.view.state()).unwrap().unwrap();
                assert_eq!(!Arc::ptr_eq(&before, &after), publish);
            }};
        }
        match self.pin["dialect"].as_str().unwrap() {
            "css" => run!(CssUnitClockScheduler, CssUnitIdleClock, css_syntax_utf16),
            "less" => run!(LessUnitClockScheduler, CssUnitIdleClock, less_syntax_utf16),
            "json" => run!(JsonUnitClockScheduler, JsonUnitIdleClock, json_syntax_utf16),
            _ => run!(SassUnitClockScheduler, CssUnitIdleClock, sass_syntax_utf16),
        }
    }
}
