//! The pinned parse worker is one view plugin, not one plugin per parser.
//! Replace only the language job. A host ticket from the old type is invalid.
use crate::language::unit_language::viewport::{Revision, clock::Window, scheduler::wake_input};
use crate::{
    EditError,
    utf16::{EditorState, Extension, Facet},
};
use codemirror_language::utf16::parse_worker::{IdleParser, ParseWorker};
use codemirror_view::view::utf16::{ViewException, ViewPlugin, ViewPluginType, ViewUpdate};
use std::{
    any::Any,
    sync::{Arc, LazyLock, Mutex},
};

type Previous = Option<(Arc<Revision>, bool)>;
type Factory = fn(
    &EditorState,
    usize,
    Previous,
    bool,
    Arc<Mutex<Window>>,
) -> Result<Box<dyn Bound>, EditError>;
pub(super) struct Language {
    pub(super) revision: fn(&EditorState) -> Result<Option<Arc<Revision>>, EditError>,
    pub(super) create: Factory,
}

pub(super) trait Bound: Send + Sync {
    fn slot(&self) -> &dyn Any;
    fn queued(&self) -> bool;
    fn update(&self, update: &ViewUpdate) -> Result<(), EditError>;
}
impl<W: IdleParser> Bound for Arc<Mutex<Option<W>>> {
    fn slot(&self) -> &dyn Any {
        self
    }
    fn queued(&self) -> bool {
        self.lock()
            .unwrap()
            .as_ref()
            .is_some_and(|w| w.pending().is_some())
    }
    fn update(&self, update: &ViewUpdate) -> Result<(), EditError> {
        if let Some(worker) = self.lock().unwrap().as_mut() {
            worker.update(update)?;
        }
        Ok(())
    }
}

struct Active {
    kind: &'static Language,
    revision: Arc<Revision>,
    worker: Box<dyn Bound>,
}
#[derive(Default)]
struct Host {
    active: Option<Active>,
    window: Arc<Mutex<Window>>,
}
impl Host {
    fn observe(
        &mut self,
        state: &EditorState,
        end: usize,
        update: Option<&ViewUpdate>,
    ) -> Result<(), EditError> {
        let languages = state.facet(&LANGUAGES)?;
        for &kind in languages.iter() {
            let Some(revision) = (kind.revision)(state)? else {
                continue;
            };
            if let Some(update) = update {
                self.window.lock().unwrap().credit(update);
            }
            if let Some(old) = &mut self.active
                && std::ptr::eq(old.kind, kind)
            {
                if let Some(update) = update {
                    old.worker.update(update)?;
                }
                old.revision = revision;
            } else {
                let previous = self
                    .active
                    .take()
                    .map(|old| (old.revision, old.worker.queued()));
                let worker = (kind.create)(
                    state,
                    end,
                    previous,
                    update.is_some_and(wake_input),
                    self.window.clone(),
                )?;
                self.active = Some(Active {
                    kind,
                    revision,
                    worker,
                });
            }
            return Ok(());
        }
        self.active = None;
        self.window = Arc::default();
        Ok(())
    }
}
impl ViewPlugin for Host {
    fn update(&mut self, update: &ViewUpdate) -> Result<(), ViewException> {
        self.observe(
            update.state(),
            update.viewport().interval().end,
            Some(update),
        )
        .map_err(view_error)
    }
}
fn view_error(e: EditError) -> ViewException {
    ViewException::new(format!("installed parse worker: {e:?}"))
}
static LANGUAGES: LazyLock<Facet<&'static Language, Vec<&'static Language>>> =
    LazyLock::new(|| Facet::new(|values| values.iter().map(|&&kind| kind).collect()));
static HOST: LazyLock<ViewPluginType<(), Host>> = LazyLock::new(|| {
    ViewPluginType::define(|cx, _| {
        let mut host = Host::default();
        host.observe(cx.state, cx.viewport.interval().end, None)
            .map_err(view_error)?;
        Ok(host)
    })
});
static BINDING: LazyLock<Extension> = LazyLock::new(|| HOST.of(()));
pub(super) fn handle<W: IdleParser>(language: &'static Language) -> ParseWorker<W> {
    ParseWorker::shared(
        Extension::group([BINDING.clone(), LANGUAGES.of(language)]),
        |view| {
            view.plugin(&HOST)?
                .active
                .as_ref()?
                .worker
                .slot()
                .downcast_ref::<Arc<Mutex<Option<W>>>>()
                .cloned()
        },
    )
}
