//! Lifetime of a selected option's native info callback. A late reply must
//! not replace a different pane or invoke cleanup for an unmounted result.
use codemirror_native_view::NativeEditor;
use codemirror_rs::{
    autocomplete::utf16::{PickedCompletion, PublishedOptions, ViewCompletions},
    utf16::view::EditorView,
};
use gpui::{prelude::*, *};
use std::{cell::RefCell, rc::Rc, sync::Arc};

pub struct CompletionInfo {
    /// GPUI elements are single-frame values. Keep persistent resources in
    /// this closure and return their element for each presented frame.
    pub draw: Box<dyn Fn() -> AnyElement>,
    /// Text alternative for synchronous content, like the browser's
    /// aria-describedby reference. Deferred replies do not set it.
    pub description: Option<String>,
    pub destroy: Option<Box<dyn FnOnce()>>,
}
pub enum InfoResult {
    Ready(CompletionInfo),
    Pending(Task<Result<Option<CompletionInfo>, String>>),
    Empty,
}
pub type InfoFactory =
    Arc<dyn Fn(&PickedCompletion, &EditorView, &mut Window, &mut App) -> InfoResult + Send + Sync>;

#[derive(Default)]
pub(crate) struct InfoSlot {
    selection: Option<(PublishedOptions, usize)>,
    content: Rc<RefCell<Option<CompletionInfo>>>,
    lifetime: Rc<()>,
    pub description: Option<String>,
}
impl InfoSlot {
    pub fn close(&mut self) {
        self.lifetime = Rc::new(());
        self.selection = None;
        self.description = None;
        if let Some(info) = self.content.take()
            && let Some(destroy) = info.destroy
        {
            destroy();
        }
    }
    pub fn deselect(&mut self) {
        // A cleared selection invalidates a pending Promise. The tooltip
        // destroys mounted content on selecting another item or closing.
        self.selection = None;
        self.lifetime = Rc::new(());
    }
    pub fn show(
        &mut self,
        view: &EditorView,
        index: usize,
        factory: Option<&InfoFactory>,
        w: &mut Window,
        cx: &mut Context<NativeEditor>,
    ) -> Option<AnyElement> {
        let session = &ViewCompletions::get(view)?.session;
        let key = (session.displayed_publication()?.clone(), index);
        if self.selection.as_ref() != Some(&key) {
            self.close();
            self.selection = Some(key.clone());
            if let Some(create) = factory {
                match create(&session.displayed_rows()[index].item, view, w, cx) {
                    InfoResult::Ready(mut info) => {
                        self.description = info.description.take();
                        self.content.replace(Some(info));
                    }
                    InfoResult::Empty => (),
                    InfoResult::Pending(task) => {
                        let slot = Rc::downgrade(&self.content);
                        let lifetime = Rc::downgrade(&self.lifetime);
                        cx.spawn_in(w, async move |owner, cx| {
                            let info = match task.await {
                                Ok(Some(content)) => content,
                                Ok(None) => return,
                                Err(message) => {
                                    let _ = owner.update(cx, |ed, _| {
                                        codemirror_rs::utf16::view::log_exception(
                                            ed.view.state(),
                                            &codemirror_rs::view::ViewException::new(message)
                                                .with_context("completion info"),
                                        )
                                    });
                                    return;
                                }
                            };
                            let Some(slot) =
                                slot.upgrade().filter(|_| lifetime.upgrade().is_some())
                            else {
                                return;
                            };
                            let _ = owner.update(cx, move |ed, cx| {
                                if let Some(d) = ViewCompletions::get(&ed.view)
                                    && d.session.displayed_publication() == Some(&key.0)
                                    && d.session.displayed_selection() == Some(key.1)
                                {
                                    slot.replace(Some(info));
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                }
            }
        }
        self.content.borrow().as_ref().map(|i| (i.draw)())
    }
}
impl Drop for InfoSlot {
    fn drop(&mut self) {
        self.close()
    }
}
