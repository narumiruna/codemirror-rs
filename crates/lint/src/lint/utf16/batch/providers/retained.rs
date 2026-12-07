//! UI-thread access for sources that keep their editor across an await.

use std::{
    cell::RefCell,
    future::Future,
    pin::Pin,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use codemirror_state::utf16::{EditorState, TransactionPlan};
use codemirror_view::view::utf16::{EditorView, Viewport};

use super::{LintBatch, LintResult, Source, hosted};
use crate::lint::utf16::batch::ActionHost;

pub type LocalLintFuture = Pin<Box<dyn Future<Output = LintResult>>>;

/// A mounted editor. All operations must address the same editor, not
/// the currently focused pane. Dispatch and focus use the normal host paths.
pub trait LintHost: ActionHost {
    fn view_mut(&mut self) -> &mut EditorView;
}

/// Exact state and layout at one read. Call `read` again after an await or dispatch.
#[derive(Clone)]
pub struct LintViewSnapshot {
    pub state: EditorState,
    pub viewport: Viewport,
    pub focused: bool,
}

impl From<&EditorView> for LintViewSnapshot {
    fn from(view: &EditorView) -> Self {
        Self {
            state: view.state().clone(),
            viewport: view.viewport().clone(),
            focused: view.focused(),
        }
    }
}

// Action callbacks get a short-lived exclusive borrow and, if needed, a
// handle to resume later. Do not require the platform host to store a back link.
struct HostAccess<'a> {
    host: &'a mut dyn LintHost,
    retained: &'a RetainedLintView,
}

impl ActionHost for HostAccess<'_> {
    fn view(&self) -> &EditorView {
        self.host.view()
    }
    fn dispatch(&mut self, plan: TransactionPlan) -> Result<(), codemirror_state::EditError> {
        self.host.dispatch(plan)
    }
    fn focus(&mut self) {
        self.host.focus();
    }
    fn retained_view(&self) -> Option<RetainedLintView> {
        Some(self.retained.clone())
    }
}

impl LintHost for HostAccess<'_> {
    fn view_mut(&mut self) -> &mut EditorView {
        self.host.view_mut()
    }
}

struct Mounted {
    host: Box<dyn LintHost>,
    detached: Rc<RefCell<Option<LintViewSnapshot>>>,
}

impl Drop for Mounted {
    fn drop(&mut self) {
        // Release the window and all plugins. A source that still holds the
        // view can observe state-only dispatch, as after EditorView.destroy().
        if Rc::strong_count(&self.detached) > 1 {
            let mut final_view = LintViewSnapshot::from(self.host.view());
            final_view.focused = false;
            self.detached.replace(Some(final_view));
        }
    }
}

/// Does not keep the mounted editor alive. Reads use its current state even
/// after plugin reconfiguration. After destruction, only detached state can
/// change; the last visible ranges remain available. No window receives focus.
/// Reentry during exclusive access returns an error instead of blocking.
#[derive(Clone)]
pub struct RetainedLintView {
    mounted: Weak<RefCell<Mounted>>,
    detached: Rc<RefCell<Option<LintViewSnapshot>>>,
}

impl RetainedLintView {
    pub fn read(&self) -> Result<LintViewSnapshot, String> {
        if let Some(mounted) = self.mounted.upgrade() {
            return Ok(mounted.try_borrow().map_err(busy)?.host.view().into());
        }
        Ok(self
            .detached
            .try_borrow()
            .map_err(busy)?
            .as_ref()
            .ok_or("lint view is detaching")?
            .clone())
    }

    pub fn dispatch(&self, plan: TransactionPlan) -> Result<(), String> {
        if let Some(mounted) = self.mounted.upgrade() {
            return mounted
                .try_borrow_mut()
                .map_err(busy)?
                .host
                .dispatch(plan)
                .map_err(|e| format!("{e:?}"));
        }
        let mut detached = self.detached.try_borrow_mut().map_err(busy)?;
        let snapshot = detached.as_mut().ok_or("lint view is detaching")?;
        // Apply state filters/fields but do not run destroyed view listeners or plugins.
        snapshot.state = snapshot
            .state
            .prepare_transaction(&[plan.as_spec()])
            .and_then(|tr| tr.apply())
            .map_err(|e| format!("{e:?}"))?
            .state;
        Ok(())
    }

    pub fn focus(&self) -> Result<(), String> {
        if let Some(mounted) = self.mounted.upgrade() {
            mounted.try_borrow_mut().map_err(busy)?.host.focus();
        }
        Ok(())
    }
}

fn busy(_: impl std::fmt::Display) -> String {
    "lint view is in use".into()
}

/// Owns one editor on the UI thread. Use `with_host` for ordinary view updates,
/// actions and `lint_wait_time`. Use `poll` for a scheduler wake, or `force`
/// for pending work. Poll the returned futures outside `with_host`, on the same thread.
/// Drop this owner when the host destroys its editor.
pub struct LintViewDriver {
    view: RetainedLintView,
    mounted: Rc<RefCell<Mounted>>,
}

impl LintViewDriver {
    pub fn new(host: impl LintHost + 'static) -> Self {
        let detached = Rc::default();
        let mounted = Rc::new(RefCell::new(Mounted {
            host: Box::new(host),
            detached: Rc::clone(&detached),
        }));
        Self {
            view: RetainedLintView {
                mounted: Rc::downgrade(&mounted),
                detached,
            },
            mounted,
        }
    }

    pub fn with_host<T>(&mut self, f: impl FnOnce(&mut dyn LintHost) -> T) -> Result<T, String> {
        let mut mounted = self.mounted.try_borrow_mut().map_err(busy)?;
        Ok(f(&mut HostAccess {
            host: mounted.host.as_mut(),
            retained: &self.view,
        }))
    }

    pub fn retained_view(&self) -> RetainedLintView {
        self.view.clone()
    }

    pub fn force(&mut self) -> Result<Option<(RetainedLintBatch, Vec<LocalLintFuture>)>, String> {
        self.start(Instant::now(), true)
    }

    pub fn poll(
        &mut self,
        now: Instant,
    ) -> Result<Option<(RetainedLintBatch, Vec<LocalLintFuture>)>, String> {
        self.start(now, false)
    }

    fn start(
        &mut self,
        now: Instant,
        force: bool,
    ) -> Result<Option<(RetainedLintBatch, Vec<LocalLintFuture>)>, String> {
        let Some(run) = self
            .with_host(|h| hosted::pending(h.view_mut(), now, force))?
            .map_err(|e| format!("{e:?}"))?
        else {
            return Ok(None);
        };
        let view = self.retained_view();
        let batch = LintBatch::new(run.run, run.sources.len());
        let mut jobs: Vec<LocalLintFuture> = Vec::with_capacity(run.sources.len());
        for source in run.sources {
            // A synchronous source may dispatch. Do not hold a view/plugin
            // borrow while invoking it, or pass an old state to the next source.
            jobs.push(match source.0 {
                Source::Retained(run) => run(view.clone()),
                Source::Worker(run) => {
                    let mounted = self.mounted.try_borrow().map_err(busy)?;
                    let v = mounted.host.view();
                    run(v.state(), Some(v))
                }
            });
        }
        Ok(Some((RetainedLintBatch { batch, view }, jobs)))
    }
}

/// Deliver results to their originating view. A fresh callback read does not
/// replace the run's original document-identity check. Report errors to the host.
pub struct RetainedLintBatch {
    batch: LintBatch,
    view: RetainedLintView,
}

impl RetainedLintBatch {
    pub fn complete(
        &mut self,
        index: usize,
        result: LintResult,
        now: Instant,
    ) -> Result<bool, String> {
        let plan = self
            .batch
            .complete_for(&self.view.read()?.state, index, result, now)?;
        self.publish(plan)
    }

    pub fn wait_time(&self, now: Instant) -> Option<Duration> {
        self.batch.wait_time(now)
    }

    pub fn take_due(&mut self, now: Instant) -> Result<bool, String> {
        let plan = self
            .batch
            .take_due_for(&self.view.read()?.state, now)
            .map_err(|e| format!("{e:?}"))?;
        self.publish(plan)
    }

    fn publish(&self, plan: Option<TransactionPlan>) -> Result<bool, String> {
        if let Some(plan) = plan {
            self.view.dispatch(plan)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
}
