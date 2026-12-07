use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_rs::{
    Assoc, EditorSelection, EditorState, Extension, Text, Transaction,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionOptionId, CompletionQuery, CompletionSession,
        CompletionStatus, SourceId, SourceResult, picked_completion,
    },
    setup::{SetupCompletion, SetupEditor, basic_setup},
    theme_one_dark::{Color, completion_selection_colors, one_dark, tooltip_surface_colors},
    view::{keymap::KeyPlatform, selection_layers::SelectionGeometry, update_listener},
};
use gpui::{
    Context, MouseButton, Role, ScrollHandle, WeakEntity, Window, div, prelude::*, px, rgba,
};

use crate::{
    PaintProbe,
    layout::{Layout, pixel},
};

const PREFIX: usize = "é ".len();
const SOURCE: &str = "é a";
const ROW: f32 = 24.;
const WIDTH: f32 = 148.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    Keyboard,
    Pointer,
    Composition,
}

pub struct CompletionProbe {
    session: CompletionSession,
    updates: Arc<Mutex<Vec<(EditorState, Transaction)>>>,
    armed: Option<Duration>,
    scene: Scene,
    held: Option<CompletionQuery>,
    list_scroll: ScrollHandle,
    revealed: Option<(usize, CompletionOptionId)>,
}

impl CompletionProbe {
    pub fn start(scene: Scene) -> (SetupEditor<()>, Self) {
        let delayed = scene == Scene::Pointer;
        let updates = Arc::new(Mutex::new(Vec::new()));
        let sink = updates.clone();
        let ext = Extension::group([
            if delayed {
                Extension::default()
            } else {
                one_dark()
            },
            update_listener(move |update| {
                sink.lock().unwrap().extend(
                    update
                        .transactions
                        .iter()
                        .map(|step| (step.state.clone(), step.transaction.clone())),
                );
                Ok(())
            }),
        ]);
        let state = EditorState::create_from_text(
            Text::new(SOURCE),
            Some(EditorSelection::single(SOURCE.len(), SOURCE.len())),
            ext,
        )
        .unwrap();
        let setup = basic_setup(state, KeyPlatform::Linux).unwrap();
        let mut config = CompletionConfig {
            activate_on_typing: scene != Scene::Composition,
            interaction_delay: Duration::ZERO,
            ..CompletionConfig::default()
        };
        if delayed {
            config.typing_delay = Duration::from_millis(2500);
            config.interaction_delay = Duration::from_millis(4000);
        }
        let session = CompletionSession::new(
            setup.view().state(),
            config,
            [SourceId(1)]
                .into_iter()
                .chain(delayed.then_some(SourceId(2))),
        );
        (
            setup,
            Self {
                session,
                updates,
                armed: None,
                scene,
                held: None,
                list_scroll: ScrollHandle::new(),
                revealed: None,
            },
        )
    }

    pub fn composition_start(&mut self) {
        self.session.composition_start();
    }

    pub fn composition_end(&mut self, now: Duration) {
        self.observe(now);
        self.session.composition_end(now);
    }

    pub fn context(&mut self) -> SetupCompletion<'_> {
        let visible_options = self.list_scroll.bounds_for_item(0).map_or(0, |first| {
            let row = f32::from(first.size.height);
            if row > 0. {
                (f32::from(self.list_scroll.bounds().size.height) / row).floor() as usize
            } else {
                0
            }
        });
        SetupCompletion {
            session: &mut self.session,
            visible_options,
        }
    }

    fn observe(&mut self, now: Duration) {
        for (state, transaction) in std::mem::take(&mut *self.updates.lock().unwrap()) {
            if transaction.annotation(picked_completion()).is_some()
                && self.session.state().text() == state.text()
                && self
                    .session
                    .state()
                    .selection()
                    .eq_with_assoc(state.selection())
            {
                // Preset commit-character dispatch can forward the accepted pick itself.
                continue;
            }
            // This scene installs no transaction filters. The accepted pick is also the proposal.
            self.session
                .update_after_apply(&state, &transaction, &transaction, now)
                .unwrap();
        }
    }

    pub fn is_delayed(&self) -> bool {
        self.scene == Scene::Pointer
    }

    pub fn release(&mut self, now: Duration) {
        let query = self.held.take().expect("the second provider has started");
        let result = SourceResult::new(PREFIX, vec![CompletionItem::new("atom")]);
        assert!(
            self.session
                .finish_query(&query, Some(result), now)
                .unwrap()
        );
    }

    fn tick(&mut self, now: Duration) -> bool {
        let before = self.status();
        for query in self.session.take_queries(now) {
            if query.source() == SourceId(2) {
                self.held = Some(query);
                continue;
            }
            let labels: &[&str] = if self.scene != Scene::Keyboard {
                &["alpha", "alpine"]
            } else {
                &["alpha", "alpine", "amber", "angle", "apple", "atom"]
            };
            let mut result = SourceResult::new(
                PREFIX,
                labels
                    .iter()
                    .copied()
                    .map(CompletionItem::new)
                    .collect::<Vec<_>>(),
            )
            .with_valid_for({
                let ime = self.scene == Scene::Composition;
                move |value, _, _| ime || value.bytes().all(|byte| byte.is_ascii_lowercase())
            });
            if self.scene == Scene::Composition {
                result.filter = false;
                result.commit_characters = vec!['e', 'é'];
            } else {
                result.commit_characters = vec!['.'];
            }
            self.session
                .finish_query(&query, Some(result), now)
                .unwrap();
        }
        before != self.status()
    }

    pub fn status(&self) -> String {
        let phase = match self.session.status() {
            CompletionStatus::Inactive => "inactive",
            CompletionStatus::Pending => "pending",
            CompletionStatus::Active => "active",
        };
        let popup = self.session.popup();
        let labels = popup
            .iter()
            .flat_map(|popup| &popup.rows)
            .map(|row| {
                let mark = if row.selected { "*" } else { "" };
                format!("{}{mark}", row.item.label)
            })
            .collect::<Vec<_>>()
            .join(",");
        if self.scene == Scene::Pointer {
            let region = popup
                .as_ref()
                .map_or("-", |popup| if popup.disabled { "stale" } else { "live" });
            let anchor = popup.map_or_else(|| "-".into(), |popup| popup.anchor.to_string());
            format!(" pointer status={phase} popup={region} at={anchor} options=[{labels}]")
        } else {
            format!(" completion status={phase} options=[{labels}]")
        }
    }

    pub fn list(
        &mut self,
        state: &EditorState,
        layout: &mut Layout,
        entity: WeakEntity<PaintProbe>,
        active_row: std::rc::Rc<std::cell::Cell<Option<accesskit::NodeId>>>,
    ) -> Option<impl IntoElement + use<>> {
        let popup = self.session.popup();
        let selected = popup.as_ref().and_then(|popup| {
            popup
                .rows
                .iter()
                .enumerate()
                .find(|(_, row)| row.selected)
                .map(|(i, row)| (i, row.id))
        });
        if selected != self.revealed {
            if let Some((i, _)) = selected {
                self.list_scroll.scroll_to_item(i);
            }
            self.revealed = selected;
        }
        let popup = popup?;
        let rect = layout.caret_rect(popup.anchor, Assoc::After)?;
        let regular = tooltip_surface_colors(state, Color::from_rgba32(0x0000_00ff));
        let active = completion_selection_colors(state, popup.disabled);
        let selected = popup.rows.iter().position(|row| row.selected);
        let items = popup.rows.iter().map(|option| {
            let color = if option.selected { active } else { regular };
            let id = option.id;
            let entity = entity.clone();
            div()
                .h(px(ROW))
                .w_full()
                .pl(px(6.))
                .bg(rgba(color.background.rgba32()))
                .text_color(rgba(color.foreground.rgba32()))
                .child(option.item.label.clone())
                .id(option.item.label.clone())
                .role(Role::ListBoxOption)
                .aria_label(option.item.label.clone())
                .aria_selected(option.selected)
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    let _ = entity.update(cx, |view, cx| view.pick_completion(id, window, cx));
                })
        });
        let list = div()
            .absolute()
            .top(pixel(rect.bottom))
            .left(pixel(rect.left))
            .w(px(WIDTH))
            .max_h(px(ROW * 4.))
            .children(items)
            .id("completion-list")
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .role(Role::ListBox)
            .aria_label("Completions")
            .a11y_synthetic_children(move |tree| {
                active_row
                    .set(selected.and_then(|i| tree.parent_node().children().get(i).copied()));
            });
        Some(list)
    }
}

impl PaintProbe {
    fn pick_completion(&mut self, id: CompletionOptionId, window: &Window, cx: &mut Context<Self>) {
        assert!(self.focus.is_focused(window));
        let now = self.started.elapsed();
        let Some(probe) = &self.completion else {
            return;
        };
        if let Some(transaction) = probe.session.accept_pointer(id).unwrap() {
            let millis = u64::try_from(now.as_millis()).unwrap();
            self.setup
                .view_mut()
                .update(transaction.with_time(millis), (), |_| (None, ()))
                .unwrap();
        }
        self.completion_after_event(cx);
        self.report("click", &self.completion.as_ref().unwrap().status());
        cx.notify();
    }

    pub fn completion_after_event(&mut self, cx: &mut Context<Self>) {
        let now = self.started.elapsed();
        let Some(probe) = &mut self.completion else {
            return;
        };
        probe.observe(now);
        let deadline = probe.session.deadline();
        if deadline == probe.armed {
            return;
        }
        probe.armed = deadline;
        if let Some(deadline) = deadline {
            cx.spawn(async move |entity, cx| {
                cx.background_executor()
                    .timer(deadline.saturating_sub(now))
                    .await;
                let _ = entity.update(cx, |view, cx| view.completion_timer(deadline, cx));
            })
            .detach();
        }
    }

    fn completion_timer(&mut self, due: Duration, cx: &mut Context<Self>) {
        let Some(probe) = self
            .completion
            .as_mut()
            .filter(|probe| probe.armed == Some(due))
        else {
            return;
        };
        probe.armed = None;
        if probe.tick(self.started.elapsed()) {
            let status = probe.status();
            self.report("ready", &status);
            cx.notify();
        }
        self.completion_after_event(cx);
    }
}
