//! Bind the typed stock workers to the accepted view update stream.

mod binding;
use super::unit_language::viewport::{clock::ClockScheduler, scheduler::ScheduledViewport};
use std::sync::{Arc, LazyLock, Mutex};

use codemirror_language::utf16::parse_worker::{IdleParser, ParseWorker};
use codemirror_view::view::utf16::{EditorView, ViewUpdate};

use super::unit_language::viewport::scheduler::{IdleStep, IdleWork};
use crate::EditError;

pub(super) fn template_handle() -> ParseWorker<super::TemplateViewWorker> {
    static LANGUAGE: binding::Language = binding::Language {
        revision: super::TemplateViewWorker::revision,
        create: |state, end, previous, input, window| {
            let worker = super::TemplateViewWorker::hosted(state, end, previous, input, window)?;
            Ok(Box::new(Arc::new(Mutex::new(Some(worker)))))
        },
    };
    binding::handle(&LANGUAGE)
}

macro_rules! bind {
    ($language:ident, $worker:ident, $clock:ident, $viewport:ident, $error:ident) => {
        impl super::$language::$worker {
            /// View-owned scheduler installed by `stock_viewport_extension_utf16`.
            /// Poll `pending` after host events and deliver a ticket with `run`.
            /// Do not forward updates or also drive a manual worker for this view.
            pub fn view_worker() -> &'static ParseWorker<Self> {
                static LANGUAGE: binding::Language = binding::Language {
                    revision: |state| {
                        Ok(super::$language::$viewport::default()
                            .status(state)?
                            .map(|s| s.revision))
                    },
                    create: |state, end, previous, input, window| {
                        let clock = ClockScheduler::hosted(state, end, previous, input, window)?;
                        Ok(Box::new(Arc::new(Mutex::new(Some(
                            super::$language::$worker(clock),
                        )))))
                    },
                };
                static WORKER: LazyLock<ParseWorker<super::$language::$worker>> =
                    LazyLock::new(|| binding::handle(&LANGUAGE));
                &WORKER
            }
        }

        impl IdleParser for super::$language::$worker {
            type Ticket = IdleWork;
            type Step = IdleStep;
            type Clock<'a> = super::$language::$clock<'a>;
            type Error = super::$language::$error;

            fn from_context(
                context: codemirror_view::view::utf16::PluginContext<'_>,
            ) -> Result<Option<Self>, EditError> {
                super::unit_language::viewport::clock::ClockScheduler::for_view(
                    context.state,
                    context.viewport.interval().end,
                )
                .map(|clock| Some(Self(clock)))
            }
            fn bind(view: &EditorView) -> Result<Self, EditError> {
                Self::new(view)
            }
            fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
                self.update(update)
            }
            fn pending(&self) -> Option<IdleWork> {
                self.idle_work()
            }
            fn run(
                &mut self,
                view: &mut EditorView,
                ticket: &IdleWork,
                rounds: usize,
                clock: Self::Clock<'_>,
            ) -> Result<Option<IdleStep>, Self::Error> {
                self.run_idle(view, ticket, rounds, clock)
            }
        }
    };
}

bind!(
    cpp,
    CppUnitClockScheduler,
    CppUnitIdleClock,
    CppUnitViewport,
    CppUnitViewportError
);
bind!(
    css,
    CssUnitClockScheduler,
    CssUnitIdleClock,
    CssUnitViewport,
    CssUnitViewportError
);
bind!(
    go,
    GoUnitClockScheduler,
    GoUnitIdleClock,
    GoUnitViewport,
    GoUnitViewportError
);
bind!(
    java,
    JavaUnitClockScheduler,
    JavaUnitIdleClock,
    JavaUnitViewport,
    JavaUnitViewportError
);
bind!(
    json,
    JsonUnitClockScheduler,
    JsonUnitIdleClock,
    JsonUnitViewport,
    JsonUnitViewportError
);
bind!(
    less,
    LessUnitClockScheduler,
    LessUnitIdleClock,
    LessUnitViewport,
    LessUnitViewportError
);
bind!(
    lezer_grammar,
    LezerUnitClockScheduler,
    LezerUnitIdleClock,
    LezerUnitViewport,
    LezerUnitViewportError
);
bind!(
    rust,
    RustUnitClockScheduler,
    RustUnitIdleClock,
    RustUnitViewport,
    RustUnitViewportError
);
bind!(
    sass,
    SassUnitClockScheduler,
    SassUnitIdleClock,
    SassUnitViewport,
    SassUnitViewportError
);
bind!(
    wast,
    WastUnitClockScheduler,
    WastUnitIdleClock,
    WastUnitViewport,
    WastUnitViewportError
);
bind!(
    xml,
    XmlUnitClockScheduler,
    XmlUnitIdleClock,
    XmlUnitViewport,
    XmlUnitViewportError
);
bind!(
    yaml,
    YamlUnitClockScheduler,
    YamlUnitIdleClock,
    YamlUnitViewport,
    YamlUnitViewportError
);
