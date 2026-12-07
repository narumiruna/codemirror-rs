use std::{
    future::{Future, poll_fn, ready},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

use codemirror_lint::lint::{
    DiagnosticMessageRenderer, Severity,
    utf16::batch::{
        Action, ActionHost, Diagnostic, SET_DIAGNOSTICS_EFFECT, diagnostic_count,
        for_each_diagnostic,
        providers::{
            LintConfig, LintHost, LintSource, LintViewDriver, LocalLintFuture, RetainedLintView,
            linter,
        },
        set_diagnostics,
    },
};
use codemirror_state::{
    EditError,
    utf16::{
        CandidateFilterResult, Change, ChangeSet, Compartment, EditorSelection, EditorState,
        Extension, StateConfig, TextInput, TransactionPlan,
    },
};
use codemirror_view::view::utf16::{EditorView, Viewport, update_listener};

struct Host {
    view: EditorView,
    window: Rc<()>,
}
impl ActionHost for Host {
    fn view(&self) -> &EditorView {
        &self.view
    }
    fn dispatch(&mut self, plan: TransactionPlan) -> Result<(), EditError> {
        self.view.dispatch(&[plan.as_spec()])?;
        Ok(())
    }
    fn focus(&mut self) {
        assert_eq!(Rc::strong_count(&self.window), 1);
        self.view.set_focus(true).unwrap();
    }
}
impl LintHost for Host {
    fn view_mut(&mut self) -> &mut EditorView {
        &mut self.view
    }
}

fn driver(doc: &str, ext: Extension) -> (LintViewDriver, std::rc::Weak<()>) {
    let window = Rc::new(());
    let weak = Rc::downgrade(&window);
    let state = EditorState::new_with_extensions(
        TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0),
        ext,
    )
    .unwrap();
    (
        LintViewDriver::new(Host {
            view: EditorView::new(state),
            window,
        }),
        weak,
    )
}

fn select(len: usize, head: usize) -> TransactionPlan {
    let mut tr = TransactionPlan::new(ChangeSet::of(len, []).unwrap());
    tr.selection = Some(EditorSelection::single(head, head));
    tr
}
fn poll(job: &mut LocalLintFuture) -> Poll<<LocalLintFuture as Future>::Output> {
    job.as_mut().poll(&mut Context::from_waker(Waker::noop()))
}
async fn yield_once() {
    let mut first = true;
    poll_fn(|cx| {
        if std::mem::take(&mut first) {
            cx.waker().wake_by_ref();
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
}

#[test]
fn source_resumes_on_its_view_but_publication_checks_the_original_document() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let doc = vec!["abcd"; 500].join("\n");
    for phase in ["scroll", "edit", "remove", "destroy", "edit-destroy"] {
        let slot = Compartment::new();
        let source = LintSource::with_retained_view({
            let log = log.clone();
            move |v| {
                let original = v.read().unwrap();
                assert_eq!(
                    original.viewport.visible_ranges(),
                    std::slice::from_ref(&(0..50))
                );
                let log = log.clone();
                async move {
                    yield_once().await;
                    let read = v.read()?;
                    let len = read.state.text().len();
                    assert_eq!(
                        read.viewport.visible_ranges(),
                        &[len - 50..len - 30, len - 10..len]
                    );
                    log.lock().unwrap().push(format!(
                        "{phase} read sameDoc={} len={len} head={} visible=bottom",
                        u8::from(read.state.text().same_node(original.state.text())),
                        read.state.selection().main().head()
                    ));
                    v.dispatch(select(len, len))?;
                    v.focus()?;
                    let after = v.read()?;
                    log.lock().unwrap().push(format!(
                        "{phase} callback head={} focus={}",
                        after.state.selection().main().head(),
                        u8::from(after.focused)
                    ));
                    Ok(vec![Arc::new(Diagnostic::new(
                        len - 1..len,
                        Severity::Warning,
                        phase.encode_utf16().collect(),
                    ))])
                }
            }
        });
        let notifications = Arc::new(AtomicUsize::new(0));
        let observe = update_listener({
            let notifications = notifications.clone();
            move |u| {
                for tr in u.transactions() {
                    if tr
                        .transaction()
                        .effects
                        .iter()
                        .any(|e| e.get(&SET_DIAGNOSTICS_EFFECT).is_some())
                    {
                        notifications.fetch_add(1, Ordering::SeqCst);
                    }
                }
                Ok(())
            }
        });
        let (mut owner, window) = driver(
            &doc,
            Extension::group([
                observe,
                slot.of(linter(Some(source), LintConfig::default())),
            ]),
        );
        let view = owner.retained_view();
        owner
            .with_host(|h| {
                assert!(view.read().is_err()); // No deadlock or second mutable borrow.
                let first =
                    Viewport::new(h.view().state().text(), 0..50, std::iter::once(0..50)).unwrap();
                h.view_mut().set_viewport(first).unwrap();
            })
            .unwrap();
        let (mut batch, mut jobs) = owner.force().unwrap().unwrap();
        assert!(owner.force().unwrap().is_none());
        assert!(poll(&mut jobs[0]).is_pending());
        let edit = phase.starts_with("edit");
        owner
            .with_host(|h| {
                let mut tr = select(doc.len(), 1);
                if edit {
                    tr.changes = ChangeSet::of(
                        doc.len(),
                        [Change::new(0..0, h.view().state().to_text(&[33]).unwrap())],
                    )
                    .unwrap();
                }
                h.dispatch(tr).unwrap();
                let text = h.view().state().text();
                let len = text.len();
                let bottom =
                    Viewport::new(text, len - 50..len, [len - 50..len - 30, len - 10..len])
                        .unwrap();
                h.view_mut().set_viewport(bottom).unwrap();
                if phase == "remove" {
                    let mut remove = TransactionPlan::new(ChangeSet::of(len, []).unwrap());
                    remove.effects.push(slot.reconfigure(Extension::default()));
                    h.dispatch(remove).unwrap();
                }
            })
            .unwrap();
        let destroy = phase.ends_with("destroy");
        let mut owner = Some(owner);
        if destroy {
            drop(owner.take());
        }
        assert_eq!(window.upgrade().is_none(), destroy);
        let Poll::Ready(Ok(rows)) = poll(&mut jobs[0]) else {
            panic!("source did not finish")
        };
        let row = rows[0].clone();
        let published = batch.complete(0, Ok(rows), Instant::now()).unwrap();
        let state = view.read().unwrap().state;
        let mut identity = false;
        for_each_diagnostic(&state, |range, diagnostic| {
            identity = Some(range) == row.unit_range() && Arc::ptr_eq(&diagnostic, &row)
        })
        .unwrap();
        log.lock().unwrap().push(format!(
            "{phase} published={} notified={} count={} identity={}",
            u8::from(published),
            notifications.load(Ordering::SeqCst),
            diagnostic_count(&state).unwrap(),
            u8::from(identity)
        ));
    }
    assert_eq!(
        *log.lock().unwrap(),
        include_str!("fixtures/lint_retained_source.txt")
            .lines()
            .collect::<Vec<_>>()
    );
}

#[test]
fn mounted_actions_and_custom_messages_can_keep_the_same_handle() {
    thread_local! { static AFTER_ACTION: std::cell::RefCell<Option<RetainedLintView>> = const { std::cell::RefCell::new(None) }; }
    let (mut owner, window) = driver("abc", Extension::default());
    let mut row = Diagnostic::new(0..1, Severity::Info, vec![]);
    row.render_message = Some(DiagnosticMessageRenderer::new(RetainedLintView::clone));
    row.actions.push(Action::with_view(vec![70], |host, _| {
        AFTER_ACTION.set(host.retained_view());
        Ok(())
    }));
    let row = Arc::new(row);
    let rendered: RetainedLintView = row
        .render_message
        .as_ref()
        .unwrap()
        .render(&owner.retained_view())
        .unwrap();
    owner
        .with_host(|h| {
            h.dispatch(set_diagnostics(h.view().state(), vec![row.clone()]).unwrap())
                .unwrap();
            assert!(row.actions[0].run_at_marker_range(h, &row).unwrap());
        })
        .unwrap();
    let action = AFTER_ACTION.take().unwrap();
    action.dispatch(select(3, 2)).unwrap();
    assert_eq!(rendered.read().unwrap().state.selection().main().head(), 2);
    drop(owner);
    assert!(window.upgrade().is_none());
    rendered.dispatch(select(3, 1)).unwrap();
    assert_eq!(action.read().unwrap().state.selection().main().head(), 1);
}

#[test]
fn timer_starts_sources_in_order_and_does_not_hold_a_view_borrow_during_dispatch() {
    let filter = StateConfig::default().with_candidate_filter(|tr| {
        if tr.plan().selection.is_none() {
            return Ok(CandidateFilterResult::Keep);
        }
        Ok(CandidateFilterResult::Replace(select(
            tr.start().text().len(),
            2,
        )))
    });
    let a = LintSource::with_retained_view(|v| {
        let len = v.read().unwrap().state.text().len();
        v.dispatch(select(len, len)).unwrap();
        ready(Ok(vec![Arc::new(Diagnostic::new(
            0..1,
            Severity::Error,
            vec![],
        ))]))
    });
    let b = LintSource::with_view(|v| {
        assert_eq!(v.state().selection().main().head(), 2);
        vec![]
    });
    let ext = Extension::group([
        filter.into(),
        linter(Some(a), LintConfig::default()),
        linter(Some(b), LintConfig::default()),
    ]);
    let (mut first, _) = driver("abc", ext.clone());
    let (mut second, _) = driver("abc", ext);
    let now = Instant::now() + Duration::from_secs(1);
    let (mut batch, mut jobs) = first.poll(now).unwrap().unwrap();
    assert!(first.force().unwrap().is_none());
    assert_eq!(
        second
            .retained_view()
            .read()
            .unwrap()
            .state
            .selection()
            .main()
            .head(),
        0
    );
    let Poll::Ready(result) = poll(&mut jobs[0]) else {
        panic!("ready source")
    };
    assert!(!batch.complete(0, result, now).unwrap());
    assert_eq!(batch.wait_time(now), Some(Duration::from_millis(200)));
    first
        .with_host(|h| {
            h.dispatch(TransactionPlan::new(
                ChangeSet::of(
                    3,
                    [Change::new(1..2, h.view().state().to_text(&[98]).unwrap())],
                )
                .unwrap(),
            ))
            .unwrap()
        })
        .unwrap();
    assert!(!batch.take_due(now + Duration::from_millis(200)).unwrap());
    let Poll::Ready(result) = poll(&mut jobs[1]) else {
        panic!("ready source")
    };
    assert!(
        !batch
            .complete(1, result, now + Duration::from_millis(201))
            .unwrap()
    );
    assert!(second.force().unwrap().is_some());
}
